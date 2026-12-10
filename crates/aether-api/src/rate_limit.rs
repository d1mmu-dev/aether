//! Per-address runaway limits on `/api` and `/rest` (D-089), as upstream's `apiLimiter`,
//! `imageLimiter` and `subsonicLimiter`. They stop a client stuck in a loop; they protect no
//! secret (the sign-in limiter, [`crate::login_limit`], does that).

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{FromRequestParts, Request};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::json;

use crate::auth::ClientIp;

const WINDOW: Duration = Duration::from_secs(60);
/// Addresses tracked at once; past it, new addresses share one count.
const MAX_ADDRESSES: usize = 100_000;

/// A fixed-window request count per address.
pub struct RateLimiter {
    limit: u32,
    window: Duration,
    hits: Mutex<HashMap<IpAddr, (Instant, u32)>>,
}

impl RateLimiter {
    pub fn new(limit: u32, window: Duration) -> Self {
        Self {
            limit,
            window,
            hits: Mutex::new(HashMap::new()),
        }
    }

    /// Counts a request from `ip`; `Err` holds how long until its window ends.
    pub fn hit(&self, ip: IpAddr, now: Instant) -> Result<(), Duration> {
        let mut hits = self
            .hits
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut key = network(ip);
        if !hits.contains_key(&key) && hits.len() >= MAX_ADDRESSES {
            let window = self.window;
            hits.retain(|_, (start, _)| now.saturating_duration_since(*start) < window);
            if hits.len() >= MAX_ADDRESSES {
                key = wide_network(ip);
            }
        }
        let (start, count) = hits.entry(key).or_insert((now, 0));
        let used = now.saturating_duration_since(*start);
        if used >= self.window {
            *start = now;
            *count = 0;
        }
        if *count >= self.limit {
            return Err(self.window - now.saturating_duration_since(*start));
        }
        *count += 1;
        Ok(())
    }
}

/// Past [`MAX_ADDRESSES`], a new address shares the count of its wide network (IPv4 /16,
/// IPv6 /32), not one global count: a flood from one big IPv6 block then fills only its own
/// buckets and a household address keeps working (security review TM-006).
fn wide_network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V4(v4) => IpAddr::V4(Ipv4Addr::from(u32::from(v4) & 0xffff_0000)),
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & !((1u128 << 96) - 1))),
    }
}

/// An IPv6 client usually holds a whole /64, so it counts as one address.
fn network(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V4(_) => ip,
        IpAddr::V6(v6) => {
            let prefix = u128::from(v6) & !((1u128 << 64) - 1);
            IpAddr::V6(Ipv6Addr::from(prefix))
        }
    }
}

/// The limits of one server: which count a path uses.
pub struct RateLimits {
    api: RateLimiter,
    api_covers: RateLimiter,
    rest: RateLimiter,
    rest_covers: RateLimiter,
}

impl Default for RateLimits {
    /// Upstream's numbers: 5,000 a minute on `/api`, 1,500 on `/rest`, and 3,000 cover images
    /// a minute on each, counted apart so a page of covers does not use up the rest.
    fn default() -> Self {
        Self::new(5000, 1500, 3000)
    }
}

impl RateLimits {
    pub fn new(api: u32, rest: u32, covers: u32) -> Self {
        Self {
            api: RateLimiter::new(api, WINDOW),
            api_covers: RateLimiter::new(covers, WINDOW),
            rest: RateLimiter::new(rest, WINDOW),
            rest_covers: RateLimiter::new(covers, WINDOW),
        }
    }

    /// The count `path` uses; `None`: not limited (health checks, pages, assets).
    fn for_path(&self, path: &str) -> Option<&RateLimiter> {
        if let Some(rest) = under(path, "/rest") {
            let call = rest.trim_start_matches('/');
            let call = call.strip_suffix(".view").unwrap_or(call);
            return Some(if call.eq_ignore_ascii_case("getCoverArt") {
                &self.rest_covers
            } else {
                &self.rest
            });
        }
        let api = under(path, "/api")?;
        if api == "/health" {
            return None;
        }
        let podcast_cover = api.starts_with("/podcasts/") && api.ends_with("/cover");
        if under(api, "/library/cover-art").is_some() || podcast_cover {
            return Some(&self.api_covers);
        }
        Some(&self.api)
    }
}

/// The rest of `path` when it is `prefix` or lies under it by whole segments.
fn under<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(prefix)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Middleware: answers 429 with `Retry-After` once the address used up its count.
pub async fn limit(
    axum::extract::State(limits): axum::extract::State<std::sync::Arc<RateLimits>>,
    request: Request<Body>,
    next: Next,
) -> Response {
    let Some(limiter) = limits.for_path(request.uri().path()) else {
        return next.run(request).await;
    };
    let (mut parts, body) = request.into_parts();
    let Ok(ClientIp(ip)) = ClientIp::from_request_parts(&mut parts, &()).await;
    match limiter.hit(ip, Instant::now()) {
        Ok(()) => next.run(Request::from_parts(parts, body)).await,
        Err(wait) => too_many(wait),
    }
}

fn too_many(wait: Duration) -> Response {
    let secs = wait.as_secs().max(1);
    let mut response = (
        StatusCode::TOO_MANY_REQUESTS,
        axum::Json(json!({"error": "Too many requests from this address, try again later."})),
    )
        .into_response();
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(secs));
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(last: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, last))
    }

    #[test]
    fn a_full_window_refuses_until_it_ends() {
        let limiter = RateLimiter::new(3, Duration::from_secs(60));
        let start = Instant::now();
        for _ in 0..3 {
            assert_eq!(limiter.hit(v4(1), start), Ok(()));
        }
        let later = start + Duration::from_secs(20);
        assert_eq!(limiter.hit(v4(1), later), Err(Duration::from_secs(40)));
        // Another address has its own count.
        assert_eq!(limiter.hit(v4(2), later), Ok(()));
        // A new window starts afresh.
        assert_eq!(limiter.hit(v4(1), start + Duration::from_secs(60)), Ok(()));
    }

    #[test]
    fn one_ipv6_network_shares_a_count() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let now = Instant::now();
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
        let other: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(limiter.hit(a, now), Ok(()));
        assert!(limiter.hit(b, now).is_err(), "same /64");
        assert_eq!(limiter.hit(other, now), Ok(()));
    }

    #[test]
    fn past_the_address_cap_new_addresses_share_their_wide_network() {
        let limiter = RateLimiter::new(1, Duration::from_secs(60));
        let now = Instant::now();
        for i in 0..MAX_ADDRESSES as u32 {
            let ip = IpAddr::V4(Ipv4Addr::from(0x0a00_0000 + i));
            assert_eq!(limiter.hit(ip, now), Ok(()));
        }
        assert_eq!(limiter.hit(v4(1), now), Ok(()));
        assert!(limiter.hit(v4(2), now).is_err(), "shares its /16's count");
        // Another /16, and the flooding IPv6 block's neighbour, keep their own counts.
        assert_eq!(limiter.hit("198.51.100.1".parse().unwrap(), now), Ok(()));
        for _ in 0..3 {
            let _ = limiter.hit("2001:db8:1::1".parse().unwrap(), now);
        }
        assert_eq!(limiter.hit("2001:db9::1".parse().unwrap(), now), Ok(()));
        // Once the old windows ended, they are dropped and addresses count apart again.
        let later = now + Duration::from_secs(61);
        assert_eq!(limiter.hit(v4(3), later), Ok(()));
        assert_eq!(limiter.hit(v4(4), later), Ok(()));
        assert!(limiter.hits.lock().unwrap().len() < 10);
    }

    #[test]
    fn paths_use_their_own_counts() {
        let limits = RateLimits::new(1, 1, 1);
        let at = |path: &str| limits.for_path(path).map(|l| l as *const RateLimiter);
        let api = Some(&limits.api as *const _);
        let api_covers = Some(&limits.api_covers as *const _);
        let rest = Some(&limits.rest as *const _);
        let rest_covers = Some(&limits.rest_covers as *const _);
        assert_eq!(at("/api/auth/me"), api);
        assert_eq!(at("/api/library/tracks/1/stream"), api);
        assert_eq!(at("/api"), api);
        assert_eq!(at("/api/library/cover-art/abc"), api_covers);
        assert_eq!(at("/api/library/cover-art"), api_covers);
        assert_eq!(at("/api/podcasts/abc/cover"), api_covers);
        assert_eq!(at("/api/podcasts/episodes/abc/cover"), api_covers);
        assert_eq!(at("/rest/ping.view"), rest);
        assert_eq!(at("/rest/getCoverArt.view"), rest_covers);
        assert_eq!(at("/rest/getcoverart"), rest_covers);
        assert_eq!(at("/rest/getCoverArtX"), rest);
        for free in [
            "/api/health",
            "/health",
            "/",
            "/collection",
            "/apix",
            "/restful",
        ] {
            assert_eq!(at(free), None, "{free}");
        }
    }

    #[test]
    fn refusal_says_when_to_retry() {
        let response = too_many(Duration::from_millis(1500));
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()[header::RETRY_AFTER], "1");
    }
}
