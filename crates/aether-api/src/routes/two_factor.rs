//! Two-factor sign-in (M8, D-391; upstream `routes/auth.ts` `/2fa/*`, `services/users/credentials.ts`).
//! An authenticator app's six-digit code, or a one-use recovery code, after the password. Each
//! code is spent once, in the same transaction as what it allows. 2FA belongs to the account, so
//! only its main profile manages it.

use std::time::Instant;

use aether_core::cipher::Cipher;
use aether_core::totp;
use aether_db::{two_factor, users};
use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::auth::{AdminUser, AuthUser, ClientIp};
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::revoke_sessions;
use crate::state::AppState;

pub const ALREADY_ENABLED: &str = "2FA is already enabled";
const SETUP_AGAIN: &str = "Start setup again: there is no 2FA setup waiting, or it timed out";
const NOT_ENABLED: &str = "2FA is not enabled";
const UNREADABLE: &str = "2FA is on but its secret cannot be read, so it was left on";
pub const INVALID_CODE: &str = "Invalid 2FA token";
pub const INVALID_RECOVERY: &str = "Invalid recovery code";
/// How long a setup waits for the code that proves it.
const PENDING_SECS: i64 = 10 * 60;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/2fa/status", get(status))
        .route("/auth/2fa/setup", post(setup))
        .route("/auth/2fa/enable", post(enable))
        .route("/auth/2fa/disable", post(disable))
        .route("/auth/2fa/recovery-codes", post(recovery_codes))
        .route("/auth/users/{id}/reset-2fa", post(reset))
}

fn aad(kind: &str, user: Uuid) -> Vec<u8> {
    format!("two-factor:{kind}:{user}").into_bytes()
}

fn seal_list(cipher: &Cipher, user: Uuid, hashes: &[String]) -> Vec<u8> {
    let list = serde_json::to_vec(hashes).expect("a list of strings serializes");
    cipher.encrypt(&list, &aad("recovery", user))
}

fn open_list(cipher: &Cipher, user: Uuid, sealed: &[u8]) -> Option<Vec<String>> {
    let list = cipher.decrypt(sealed, &aad("recovery", user)).ok()?;
    serde_json::from_slice(&list).ok()
}

/// What a code check came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Right, and now used up.
    Spent,
    /// Wrong, already used, or 2FA is off.
    Wrong,
    /// 2FA is on but the stored secret cannot be read with the current key: nothing can prove it.
    Unreadable,
}

/// Checks and spends `code` (already [`totp::normalize`]d) for `user` on `conn`'s transaction,
/// which then holds the row: a recovery code leaves the list, an authenticator code marks its
/// step used. The caller commits only if what the code allows was also done.
pub async fn spend(
    conn: &mut PgConnection,
    cipher: &Cipher,
    user: Uuid,
    code: &str,
) -> Result<Check, ApiError> {
    let Some(stored) = two_factor::lock(conn, user).await? else {
        return Ok(Check::Wrong);
    };
    let Ok(secret) = cipher.decrypt(&stored.secret, &aad("secret", user)) else {
        tracing::warn!(%user, "2FA secret cannot be read with the current key; left as stored");
        return Ok(Check::Unreadable);
    };
    if totp::is_recovery_shaped(code) {
        let Some(mut list) = stored
            .recovery
            .as_deref()
            .and_then(|s| open_list(cipher, user, s))
        else {
            tracing::warn!(%user, "2FA recovery list cannot be read; its codes are refused");
            return Ok(Check::Wrong);
        };
        if !totp::spend_recovery(&mut list, code) {
            return Ok(Check::Wrong);
        }
        two_factor::set_recovery(conn, user, &seal_list(cipher, user, &list)).await?;
        return Ok(Check::Spent);
    }
    let now = OffsetDateTime::now_utc().unix_timestamp();
    match totp::matching_step(&secret, code, now) {
        Some(step) if two_factor::spend_step(conn, user, step).await? => Ok(Check::Spent),
        _ => Ok(Check::Wrong),
    }
}

/// The wrong-code answer, naming which kind of code was wrong.
pub fn wrong_code(code: &str) -> ApiError {
    if totp::is_recovery_shaped(code) {
        ApiError::UnauthorizedCode {
            message: INVALID_RECOVERY,
            code: "INVALID_RECOVERY_CODE",
        }
    } else {
        ApiError::UnauthorizedCode {
            message: INVALID_CODE,
            code: "INVALID_2FA_TOKEN",
        }
    }
}

fn main_only(auth: &AuthUser) -> Result<(), ApiError> {
    auth.require_session()?;
    if auth.is_main_profile() {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "Only the main profile can change two-factor sign-in",
        ))
    }
}

async fn status(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    let enabled = two_factor::is_on(&state.pool, auth.account.into_uuid()).await?;
    Ok(Json(json!({ "enabled": enabled })))
}

/// A new secret, as text and as a QR code (an SVG data URL), kept sealed for ten minutes until
/// [`enable`] gets a code for it. A new setup replaces a waiting one.
async fn setup(State(state): State<AppState>, auth: AuthUser) -> Result<Json<Value>, ApiError> {
    main_only(&auth)?;
    let user = auth.account.into_uuid();
    let secret = totp::new_secret();
    let sealed = state.cipher.encrypt(&secret, &aad("pending", user));
    if !two_factor::keep_pending(&state.pool, user, &sealed).await? {
        return Err(ApiError::BadRequest(ALREADY_ENABLED.into()));
    }
    let url = totp::otpauth_url(&secret, &auth.username);
    let svg = qrcode::QrCode::new(url.as_bytes())
        .map_err(anyhow::Error::from)?
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(220, 220)
        .quiet_zone(true)
        .build();
    let qr = format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    );
    Ok(Json(json!({
        "secret": totp::secret_text(&secret),
        "otpauthUrl": url,
        "qrCode": qr,
    })))
}

#[derive(Deserialize)]
struct CodeBody {
    #[serde(default)]
    token: String,
    /// The account password: a stolen session alone cannot turn 2FA on (audit A-3).
    #[serde(default)]
    password: String,
}

/// Counts a code attempt for `user` from `ip` in the sign-in limiter, so codes cannot be guessed
/// through these routes faster than through sign-in.
fn limit(
    state: &AppState,
    ip: std::net::IpAddr,
    user: Uuid,
) -> Result<crate::login_limit::Attempt<'_>, ApiError> {
    let key = format!("2fa:{user}");
    state
        .login_limit
        .begin(ip, &key, Instant::now())
        .map_err(|blocked| ApiError::RateLimited {
            retry_after_secs: blocked.retry_after_secs(),
        })
}

async fn enable(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    auth: AuthUser,
    ApiJson(body): ApiJson<CodeBody>,
) -> Result<Json<Value>, ApiError> {
    main_only(&auth)?;
    let user = auth.account.into_uuid();
    if two_factor::is_on(&state.pool, user).await? {
        return Err(ApiError::BadRequest(ALREADY_ENABLED.into()));
    }
    let attempt = limit(&state, ip, user)?;
    if body.password.is_empty() {
        return Err(ApiError::BadRequest("Password is required".into()));
    }
    let account = users::find_by_id(&state.pool, user)
        .await?
        .ok_or(ApiError::NotFound("User not found"))?;
    let permit = state.password_permit().await?;
    let password = body.password.clone();
    let right = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        aether_core::auth::verify_password(&password, &account.password_hash)
    })
    .await
    .map_err(anyhow::Error::from)?;
    if !right {
        return Err(ApiError::BadRequest("Invalid password".into()));
    }
    let pending = two_factor::pending(&state.pool, user)
        .await?
        .filter(|p| (OffsetDateTime::now_utc() - p.made_at).whole_seconds() <= PENDING_SECS);
    let Some(pending) = pending else {
        return Err(ApiError::BadRequest(SETUP_AGAIN.into()));
    };
    let Ok(secret) = state.cipher.decrypt(&pending.secret, &aad("pending", user)) else {
        return Err(ApiError::BadRequest(SETUP_AGAIN.into()));
    };
    let code = totp::normalize(&body.token);
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let Some(step) = totp::matching_step(&secret, &code, now).filter(|s| *s > pending.last_step)
    else {
        return Err(ApiError::BadRequest(
            "Invalid token. Please try again.".into(),
        ));
    };
    let (codes, hashes) = totp::new_recovery_codes();
    let sealed_secret = state.cipher.encrypt(&secret, &aad("secret", user));
    let sealed_list = seal_list(&state.cipher, user, &hashes);
    let on = two_factor::enable(
        &state.pool,
        user,
        &pending.secret,
        &sealed_secret,
        &sealed_list,
        step,
    )
    .await?;
    if !on {
        let now_on = two_factor::is_on(&state.pool, user).await?;
        return Err(ApiError::BadRequest(
            if now_on { ALREADY_ENABLED } else { SETUP_AGAIN }.into(),
        ));
    }
    attempt.success();
    tracing::info!(%user, "2FA turned on");
    // Sign-ins made without the second factor end; this one goes on with a new token.
    aether_db::auth_sessions::delete_account(&state.pool, auth.account, auth.session).await?;
    let version = users::bump_token_version(&state.pool, user).await?;
    if let Some(sid) = auth.session {
        aether_db::auth_sessions::set_version(&state.pool, sid, version).await?;
    }
    revoke_sessions(&state, auth.account);
    let token = match auth.session {
        Some(sid) => state.jwt.issue_session_access(
            auth.account,
            auth.profile,
            &auth.username,
            &auth.role,
            version,
            sid,
        ),
        None => state.jwt.issue_access(
            auth.account,
            auth.profile,
            &auth.username,
            &auth.role,
            version,
        ),
    };
    Ok(Json(json!({
        "message": "2FA enabled successfully",
        "recoveryCodes": codes,
        "token": token,
    })))
}

#[derive(Deserialize)]
struct ProveBody {
    #[serde(default)]
    password: String,
    #[serde(default)]
    token: String,
}

/// The password and a current code (or a recovery code), then `change` on the same transaction;
/// the code is spent only if `change` made its change.
async fn prove_and<T, F>(
    state: &AppState,
    ip: std::net::IpAddr,
    auth: &AuthUser,
    body: ProveBody,
    change: F,
) -> Result<T, ApiError>
where
    F: AsyncFnOnce(&mut PgConnection, Uuid) -> Result<Option<T>, ApiError>,
{
    main_only(auth)?;
    let user = auth.account.into_uuid();
    if body.password.is_empty() {
        return Err(ApiError::BadRequest("Password is required".into()));
    }
    let attempt = limit(state, ip, user)?;
    let account = users::find_by_id(&state.pool, user)
        .await?
        .ok_or(ApiError::NotFound("User not found"))?;
    let permit = state.password_permit().await?;
    let password = body.password;
    let right = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        aether_core::auth::verify_password(&password, &account.password_hash)
    })
    .await
    .map_err(anyhow::Error::from)?;
    if !right {
        return Err(ApiError::BadRequest("Invalid password".into()));
    }
    if !two_factor::is_on(&state.pool, user).await? {
        return Err(ApiError::BadRequest(NOT_ENABLED.into()));
    }
    let code = totp::normalize(&body.token);
    let mut tx = state.pool.begin().await?;
    match spend(&mut tx, &state.cipher, user, &code).await? {
        Check::Spent => {}
        Check::Wrong => return Err(ApiError::BadRequest(INVALID_CODE.into())),
        Check::Unreadable => return Err(ApiError::Conflict(UNREADABLE)),
    }
    let Some(value) = change(&mut tx, user).await? else {
        return Err(ApiError::BadRequest(NOT_ENABLED.into()));
    };
    tx.commit().await?;
    attempt.success();
    Ok(value)
}

async fn disable(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    auth: AuthUser,
    ApiJson(body): ApiJson<ProveBody>,
) -> Result<Json<Value>, ApiError> {
    prove_and(&state, ip, &auth, body, async |conn, user| {
        Ok(two_factor::disable(conn, user).await?.then_some(()))
    })
    .await?;
    tracing::info!(user = %auth.account.into_uuid(), "2FA turned off");
    Ok(Json(json!({ "message": "2FA disabled successfully" })))
}

/// Replaces the whole recovery list with ten new codes, shown once. 2FA stays on.
async fn recovery_codes(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    auth: AuthUser,
    ApiJson(body): ApiJson<ProveBody>,
) -> Result<Json<Value>, ApiError> {
    let cipher = state.cipher.clone();
    let codes = prove_and(&state, ip, &auth, body, async move |conn, user| {
        let (codes, hashes) = totp::new_recovery_codes();
        two_factor::set_recovery(conn, user, &seal_list(&cipher, user, &hashes)).await?;
        Ok(Some(codes))
    })
    .await?;
    Ok(Json(json!({ "recoveryCodes": codes })))
}

/// An admin turns 2FA off for a person who cannot sign in with it; their sessions end.
async fn reset(
    State(state): State<AppState>,
    admin: AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    admin.0.require_session()?;
    let id = Uuid::parse_str(&id).map_err(|_| ApiError::NotFound("User not found"))?;
    if !two_factor::reset(&state.pool, id).await? {
        return Err(ApiError::NotFound("User not found"));
    }
    aether_db::auth_sessions::delete_account(
        &state.pool,
        aether_core::profile::AccountId::new(id),
        None,
    )
    .await?;
    revoke_sessions(&state, aether_core::profile::AccountId::new(id));
    tracing::info!(admin = %admin.0.account.into_uuid(), user = %id, "2FA reset by an admin");
    Ok(Json(json!({ "message": "2FA turned off" })))
}
