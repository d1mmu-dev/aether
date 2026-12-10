use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use aether_core::auth::TokenKind;
use aether_core::profile::{AccountId, ProfileId, ProfileKind};
use aether_db::users;
use axum::extract::{ConnectInfo, FromRequestParts, Query};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;

use crate::error::ApiError;
use crate::state::AppState;

/// The caller of a request: an account and the profile it acts as (D-241). Per-profile data
/// is keyed by `profile`, credentials and account state by `account`; on the main profile the
/// two ids are equal, so the types keep them apart.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthUser {
    pub account: AccountId,
    pub profile: ProfileId,
    pub profile_kind: ProfileKind,
    /// The account's username.
    pub username: String,
    /// The account's role.
    pub role: String,
    /// The account's `token_version` that this session was checked against.
    pub token_version: i32,
    /// The sign-in session the token names (`None`: a token without one, e.g. a stream token).
    pub session: Option<uuid::Uuid>,
    /// The app token an `/api` request signed in with as `X-API-Key` (D-073).
    pub app_token: Option<uuid::Uuid>,
}

impl AuthUser {
    pub fn is_main_profile(&self) -> bool {
        self.profile_kind == ProfileKind::Main
    }

    /// Admin rights: an admin account acting as its main profile (D-241). A kids or standard
    /// profile of an admin account is not an admin.
    pub fn is_admin(&self) -> bool {
        self.role == users::ROLE_ADMIN && self.is_main_profile()
    }

    /// Refuses an app token (D-073): credentials, profiles, users and sessions are managed only
    /// from a signed-in session, as Subsonic's user management needs the password (D-098).
    pub fn require_session(&self) -> Result<(), ApiError> {
        match self.app_token {
            None => Ok(()),
            Some(_) => Err(ApiError::Forbidden(
                "An app token cannot do this; sign in to the web app",
            )),
        }
    }
}

impl AuthUser {
    /// The sign-in session of this request, for routes that hand out a new access token: an
    /// app token is refused ([`Self::require_session`]), and so is a token without a session,
    /// so a re-issued token can always be ended by signing out (audit quality A-3).
    pub fn session_id(&self) -> Result<uuid::Uuid, ApiError> {
        self.require_session()?;
        self.session
            .ok_or(ApiError::Unauthorized("Not authenticated"))
    }
}

/// The `X-API-Key` header, if any.
fn api_key(headers: &HeaderMap) -> Option<&str> {
    headers
        .get("x-api-key")?
        .to_str()
        .ok()
        .filter(|key| !key.is_empty())
}

/// The profile an app token belongs to (D-073), recording its use.
async fn authenticate_app_token(state: &AppState, key: &str) -> Result<AuthUser, ApiError> {
    let owner = aether_db::api_keys::find_by_hash(&state.pool, &aether_core::app_token::hash(key))
        .await?
        .ok_or(ApiError::Unauthorized("Not authenticated"))?;
    state.app_token_used(owner.key_id, std::time::Instant::now());
    Ok(AuthUser {
        account: owner.user.account(),
        profile: owner.profile,
        profile_kind: owner.profile_kind,
        username: owner.user.username,
        role: owner.user.role,
        token_version: owner.user.token_version,
        session: None,
        app_token: Some(owner.key_id),
    })
}

pub fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
        .filter(|token| !token.is_empty())
}

/// Whether `path` is a media path where `<audio>`/`<img>` cannot send headers: a stream, a
/// podcast preview sample, the cover-art proxy, or a legacy podcast cover redirect link
/// (Task 15) that itself carries a `?token=` on to the proxy.
fn is_media_path(path: &str) -> bool {
    path.ends_with("/stream")
        || path.ends_with("/snippet")
        || path.ends_with("/cover")
        || path.starts_with("/api/library/cover-art")
}

/// The request's full path: inside `nest("/api", ..)` the request URI has the prefix stripped;
/// the original keeps it.
fn original_path(parts: &Parts) -> &str {
    parts
        .extensions
        .get::<axum::extract::OriginalUri>()
        .map_or_else(|| parts.uri.path(), |original| original.0.path())
}

/// The `?token=` value, only on media paths ([`is_media_path`]).
fn query_token(parts: &Parts) -> Option<String> {
    if !is_media_path(original_path(parts)) {
        return None;
    }
    let Query(mut params) = Query::<HashMap<String, String>>::try_from_uri(&parts.uri).ok()?;
    params.remove("token").filter(|token| !token.is_empty())
}

/// The request's token: the `Authorization: Bearer` header first, then `?token=` on media paths.
pub fn token_from_request(parts: &Parts) -> Option<String> {
    bearer_token(&parts.headers)
        .map(str::to_owned)
        .or_else(|| query_token(parts))
}

/// The session a token names, if it is a live access token (or a stream token on a media
/// path): its account's `token_version` still matches and its profile still belongs to that
/// account. A token without `profileId` is the main profile's.
pub async fn authenticate(
    state: &AppState,
    token: &str,
    path: &str,
) -> Result<Option<AuthUser>, ApiError> {
    let Ok(claims) = state.jwt.decode(token) else {
        return Ok(None);
    };
    match claims.kind() {
        None => return Ok(None),
        Some(TokenKind::Stream) if !is_media_path(path) => return Ok(None),
        Some(TokenKind::Access | TokenKind::Stream) => {}
    }
    let Some(session) =
        users::find_session(&state.pool, claims.account(), claims.profile()).await?
    else {
        return Ok(None);
    };
    if session.token_version != claims.token_version {
        return Ok(None);
    }
    // A token of a signed-out session dies with it (audit A-2).
    if let Some(sid) = claims.sid
        && !aether_db::auth_sessions::is_live(&state.pool, sid, session.account, session.profile)
            .await?
    {
        return Ok(None);
    }
    debug_assert!(
        session.profile_kind.fits(session.account, session.profile),
        "a session's profile kind contradicts its id"
    );
    Ok(Some(AuthUser {
        account: session.account,
        profile: session.profile,
        profile_kind: session.profile_kind,
        username: session.username,
        role: session.role,
        token_version: session.token_version,
        session: claims.sid,
        app_token: None,
    }))
}

/// An authenticated admin ([`AuthUser::is_admin`]: role admin on the main profile) in a signed-in
/// session. A missing or bad token is 401 (from `AuthUser`), anyone else is 403: an app token
/// lives in a third-party app, so a leaked one must not delete files or change server settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin() {
            return Err(ApiError::Forbidden("Admin access required"));
        }
        user.require_session()?;
        Ok(Self(user))
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, ApiError> {
        let user = session_of(parts, state).await?;
        // A kids profile's answer is shaped on the way out (`crate::kids`).
        if user.profile_kind == ProfileKind::Kids
            && let Some(slot) = parts.extensions.get::<crate::kids::KidsSlot>()
        {
            slot.mark(user.profile.into_uuid());
        }
        Ok(user)
    }
}

async fn session_of(parts: &mut Parts, state: &AppState) -> Result<AuthUser, ApiError> {
    {
        let path = original_path(parts).to_owned();
        let path = path.as_str();
        // A bad header falls through to a valid `?token=` on media paths, as upstream does.
        if let Some(token) = bearer_token(&parts.headers)
            && let Some(user) = authenticate(state, token, path).await?
        {
            return Ok(user);
        }
        if let Some(key) = api_key(&parts.headers) {
            return authenticate_app_token(state, key).await;
        }
        let token = query_token(parts).ok_or(ApiError::Unauthorized("Not authenticated"))?;
        // A URL leaks (history, logs, `Referer`), so only a stream token, which reaches media and
        // nothing else, is taken from it; an access token in `?token=` is refused (M8, D-389).
        let stream = state.jwt.decode(&token).ok().and_then(|c| c.kind());
        if stream != Some(TokenKind::Stream) {
            return Err(ApiError::Unauthorized("Not authenticated"));
        }
        authenticate(state, &token, path)
            .await?
            .ok_or(ApiError::Unauthorized("Not authenticated"))
    }
}

/// Reverse proxies whose `X-Forwarded-For` is believed (`AETHER_TRUSTED_PROXIES`, audit A-5).
/// The server adds it to every request as an extension; without it no header is read.
#[derive(Debug, Clone, Default)]
pub struct TrustedProxies(std::sync::Arc<[ipnet::IpNet]>);

impl TrustedProxies {
    pub fn new(nets: &[ipnet::IpNet]) -> Self {
        Self(nets.into())
    }

    pub fn trusts(&self, ip: IpAddr) -> bool {
        self.0.iter().any(|net| net.contains(&ip))
    }

    /// The client behind `peer`. A peer that is not a trusted proxy is the client itself, so a
    /// forged header changes nothing. Behind trusted proxies it is the right-most
    /// `X-Forwarded-For` hop that is not one of them; an unparsable hop ends the walk there.
    pub fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = peer.to_canonical();
        if !self.trusts(peer) {
            return peer;
        }
        let hops: Vec<&str> = headers
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(','))
            .map(str::trim)
            .collect();
        let mut client = peer;
        for hop in hops.iter().rev() {
            let Ok(ip) = hop.parse::<IpAddr>() else { break };
            client = ip.to_canonical();
            if !self.trusts(client) {
                break;
            }
        }
        client
    }
}

/// The client address: the TCP peer, or behind a trusted reverse proxy the address it forwards
/// ([`TrustedProxies`]). Without connect info (in-process tests) the peer is `0.0.0.0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        // The extractor also honours `MockConnectInfo`, which tests layer on.
        let ip = match ConnectInfo::<SocketAddr>::from_request_parts(parts, state).await {
            Ok(info) => info.0.ip(),
            Err(_) => {
                static WARNED: std::sync::Once = std::sync::Once::new();
                WARNED.call_once(|| {
                    tracing::warn!(
                        "no connect info: every client shares one address; serve with \
                         into_make_service_with_connect_info"
                    );
                });
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            }
        };
        let ip = match parts.extensions.get::<TrustedProxies>() {
            Some(proxies) => proxies.client(ip, &parts.headers),
            None => ip,
        };
        Ok(Self(ip))
    }
}

#[cfg(test)]
mod trusted_proxy_tests {
    use super::*;
    use axum::http::HeaderValue;

    fn xff(values: &[&str]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for v in values {
            h.append("x-forwarded-for", HeaderValue::from_str(v).unwrap());
        }
        h
    }
    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn an_untrusted_peer_is_the_client_whatever_it_forwards() {
        let none = TrustedProxies::default();
        assert_eq!(
            none.client(ip("10.0.0.2"), &xff(&["1.2.3.4"])),
            ip("10.0.0.2")
        );
        let one = TrustedProxies::new(&["10.0.0.2".parse::<IpAddr>().unwrap().into()]);
        assert_eq!(
            one.client(ip("10.0.0.9"), &xff(&["1.2.3.4"])),
            ip("10.0.0.9")
        );
    }

    #[test]
    fn behind_trusted_proxies_the_rightmost_untrusted_hop_is_the_client() {
        let p = TrustedProxies::new(&["10.0.0.0/8".parse().unwrap(), "::1/128".parse().unwrap()]);
        // A client-sent (forged) left part is ignored: the proxy appended the real address last.
        let h = xff(&["6.6.6.6, 203.0.113.7", "10.0.0.3"]);
        assert_eq!(p.client(ip("10.0.0.2"), &h), ip("203.0.113.7"));
        assert_eq!(p.client(ip("::ffff:10.0.0.2"), &h), ip("203.0.113.7"));
        assert_eq!(
            p.client(ip("::1"), &xff(&["2001:db8::1"])),
            ip("2001:db8::1")
        );
        // No header, only proxies, or garbage: the last good address.
        assert_eq!(p.client(ip("10.0.0.2"), &HeaderMap::new()), ip("10.0.0.2"));
        assert_eq!(
            p.client(ip("10.0.0.2"), &xff(&["10.0.0.5"])),
            ip("10.0.0.5")
        );
        assert_eq!(
            p.client(ip("10.0.0.2"), &xff(&["1.2.3.4, junk"])),
            ip("10.0.0.2")
        );
    }
}
