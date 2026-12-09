//! Sign-in sessions on the wire (audit A-2, A-6; owner decisions 2026-12-04).
//!
//! A sign-in creates a row in `auth_sessions` and an opaque refresh token. Browsers keep the token
//! in an `HttpOnly` cookie scoped to `/api/auth`, so page script (and an XSS) never sees it; other
//! clients get it in the JSON body, as before. Access tokens are short and name their session, so
//! signing out ends them at once.

use aether_core::auth::{REFRESH_TTL_SECS, new_refresh_token};
use aether_core::profile::{AccountId, ProfileId};
use aether_db::auth_sessions;
use axum::http::header::{COOKIE, HOST, ORIGIN, SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::Response;
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::AppState;

/// The refresh cookie's name.
pub const COOKIE_NAME: &str = "aether_refresh";
/// Sent only to the routes that use it.
const COOKIE_PATH: &str = "/api/auth";

/// Who a new session belongs to and what its access token says.
pub struct Owner<'a> {
    pub account: AccountId,
    pub profile: ProfileId,
    pub username: &'a str,
    pub role: &'a str,
    pub token_version: i32,
}

/// A started session: its access token and the refresh token to hand out.
pub struct Started {
    pub sid: Uuid,
    pub access: String,
    pub refresh: String,
}

/// After a password change or turning 2FA on: every other sign-in of the account ends, this
/// one (`sid`) moves to the new token `version` and gets a fresh access token.
pub async fn keep_only(
    state: &AppState,
    auth: &crate::auth::AuthUser,
    sid: Uuid,
    version: i32,
) -> Result<String, ApiError> {
    auth_sessions::delete_account(&state.pool, auth.account, Some(sid)).await?;
    auth_sessions::set_version(&state.pool, sid, version).await?;
    crate::revoke_sessions(state, auth.account);
    Ok(state.jwt.issue_session_access(
        auth.account,
        auth.profile,
        &auth.username,
        &auth.role,
        version,
        sid,
    ))
}

pub fn ttl() -> time::Duration {
    time::Duration::seconds(REFRESH_TTL_SECS)
}

/// Starts a sign-in session for `owner`.
pub async fn start(
    state: &AppState,
    owner: &Owner<'_>,
    headers: &HeaderMap,
) -> Result<Started, ApiError> {
    let (refresh, hash) = new_refresh_token();
    let agent = headers.get(USER_AGENT).and_then(|v| v.to_str().ok());
    let sid = auth_sessions::create(
        &state.pool,
        owner.account,
        owner.profile,
        owner.token_version,
        &hash,
        ttl(),
        agent,
    )
    .await?;
    let access = state.jwt.issue_session_access(
        owner.account,
        owner.profile,
        owner.username,
        owner.role,
        owner.token_version,
        sid,
    );
    Ok(Started {
        sid,
        access,
        refresh,
    })
}

/// Whether the browser reached us over HTTPS: directly is impossible here (no TLS), so a proxy's
/// `X-Forwarded-Proto` or the page's own `Origin` says so. Either only adds `Secure`.
fn secure(headers: &HeaderMap) -> bool {
    let proto = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("https"));
    let origin = headers
        .get(ORIGIN)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("https://"));
    proto || origin
}

fn cookie(value: &str, max_age: i64, headers: &HeaderMap) -> HeaderValue {
    let secure = if secure(headers) { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE_NAME}={value}; Path={COOKIE_PATH}; Max-Age={max_age}; HttpOnly; SameSite=Strict{secure}"
    ))
    .expect("cookie values are base64url")
}

/// Adds the refresh cookie to `response`.
pub fn set_cookie(response: &mut Response, refresh: &str, headers: &HeaderMap) {
    response
        .headers_mut()
        .append(SET_COOKIE, cookie(refresh, REFRESH_TTL_SECS, headers));
}

/// Makes the browser forget the refresh cookie.
pub fn clear_cookie(response: &mut Response, headers: &HeaderMap) {
    response
        .headers_mut()
        .append(SET_COOKIE, cookie("", 0, headers));
}

/// The refresh token in the request's cookie.
pub fn cookie_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get_all(COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE_NAME)
        .map(|(_, value)| value.to_owned())
        .filter(|v| !v.is_empty())
}

/// A cookie-borne request from another site is refused (`SameSite=Strict` already keeps the
/// cookie away; this also covers browsers that ignore it). No `Origin` (same-origin GETs, older
/// clients) passes.
pub fn same_origin(headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(ORIGIN).and_then(|v| v.to_str().ok()) else {
        return true;
    };
    let origin_host = origin
        .split_once("://")
        .map_or(origin, |(_, rest)| rest)
        .trim_end_matches('/');
    [headers.get("x-forwarded-host"), headers.get(HOST)]
        .into_iter()
        .flatten()
        .filter_map(|v| v.to_str().ok())
        .any(|host| host.eq_ignore_ascii_case(origin_host))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.append(*k, HeaderValue::from_str(v).unwrap());
        }
        h
    }

    #[test]
    fn the_cookie_is_http_only_strict_and_scoped() {
        let c = cookie("abc", 10, &headers(&[]));
        let c = c.to_str().unwrap();
        assert!(c.starts_with("aether_refresh=abc; Path=/api/auth; Max-Age=10; HttpOnly"));
        assert!(c.contains("SameSite=Strict"));
        assert!(!c.contains("Secure"));
        let c = cookie("abc", 10, &headers(&[("x-forwarded-proto", "https")]));
        assert!(c.to_str().unwrap().ends_with("; Secure"));
    }

    #[test]
    fn the_token_is_read_among_other_cookies() {
        let h = headers(&[("cookie", "a=1; aether_refresh=tok; b=2")]);
        assert_eq!(cookie_token(&h).as_deref(), Some("tok"));
        assert_eq!(
            cookie_token(&headers(&[("cookie", "aether_refresh=")])),
            None
        );
        assert_eq!(cookie_token(&headers(&[])), None);
    }

    #[test]
    fn another_sites_origin_is_refused() {
        let host = ("host", "music.example:3030");
        assert!(same_origin(&headers(&[host])));
        assert!(same_origin(&headers(&[
            host,
            ("origin", "http://music.example:3030")
        ])));
        assert!(!same_origin(&headers(&[
            host,
            ("origin", "https://evil.example")
        ])));
        assert!(same_origin(&headers(&[
            host,
            ("x-forwarded-host", "music.example"),
            ("origin", "https://music.example")
        ])));
    }
}
