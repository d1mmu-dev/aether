//! `/api/profiles` (M-PROF, D-243): the account's profiles. Every profile of the account may list
//! them and switch to one; only the main profile manages them (create, rename, kind, avatar,
//! delete; owner answer Q3). A profile of another account, or an id that is not one, is 404
//! "Profile not found" on every route, for admins too (Q4): nothing tells whether it exists.

use aether_api_types::profiles::{
    CreateProfile, Profile, ProfileKind, ProfilesResponse, SetProfilePin, SwitchProfile,
    SwitchResponse, UpdateProfile, is_avatar_preset, is_valid_pin, switch_is_locked,
};
use aether_core::profile::{self as core, MAX_PROFILE_NAME_CHARS, MAX_PROFILES, ProfileId};
use aether_db::profiles::{self, NewProfile, ProfileError, ProfileUpdate};
use axum::Json;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{post, put};
use serde_json::{Value, json};

use super::auth::profile_body;
use crate::auth::{AuthUser, ClientIp};
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/profiles", post(create).get(list))
        .route("/profiles/{id}", put(update).delete(remove))
        .route("/profiles/{id}/switch", post(switch))
        .route("/profiles/pin", put(set_pin))
        .route("/profiles/{id}/allowed", axum::routing::get(allowed))
        .route(
            "/profiles/{id}/allowed/{kind}/{item}",
            put(allow).delete(disallow),
        )
}

/// A kids profile of the caller's account, for its parent (the main profile, signed in).
async fn kids_profile(state: &AppState, user: &AuthUser, raw: &str) -> Result<ProfileId, ApiError> {
    manager(user)?;
    let id = profile_id(raw)?;
    match profiles::find(&state.pool, user.account, id).await? {
        Some(p) if p.kind == core::ProfileKind::Kids => Ok(id),
        Some(_) => Err(ApiError::BadRequest(
            "Only a kids profile has approvals".into(),
        )),
        None => Err(NOT_FOUND),
    }
}

/// `GET /api/profiles/{id}/allowed`: what the parent approved; empty means the whole library
/// except explicit music (D-246 follow-up).
async fn allowed(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<aether_api_types::profiles::KidsAllowedResponse>, ApiError> {
    let id = kids_profile(&state, &user, &id).await?;
    let items = aether_db::kids::allowed(&state.pool, id.into_uuid())
        .await?
        .into_iter()
        .map(|a| aether_api_types::profiles::KidsAllowed {
            kind: a.kind,
            id: a.item_id,
            name: a.name,
            detail: a.detail,
        })
        .collect();
    Ok(Json(aether_api_types::profiles::KidsAllowedResponse {
        items,
    }))
}

fn allow_target(
    kind: &str,
    item: &str,
) -> Result<(aether_db::kids::AllowKind, uuid::Uuid), ApiError> {
    let kind = aether_db::kids::AllowKind::parse(kind)
        .ok_or_else(|| ApiError::BadRequest("Kind must be artist, album or playlist".into()))?;
    let item = item.parse().map_err(|_| ApiError::NotFound("Not found"))?;
    Ok((kind, item))
}

/// `PUT /api/profiles/{id}/allowed/{kind}/{item}`: approves an artist, album or playlist.
async fn allow(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, kind, item)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    let id = kids_profile(&state, &user, &id).await?;
    let (kind, item) = allow_target(&kind, &item)?;
    if !aether_db::kids::exists(&state.pool, kind, item).await? {
        return Err(ApiError::NotFound("Not found"));
    }
    aether_db::kids::allow(&state.pool, id.into_uuid(), kind, item).await?;
    state.kids.forget(id.into_uuid());
    Ok(Json(json!({ "allowed": true })))
}

/// `DELETE /api/profiles/{id}/allowed/{kind}/{item}`.
async fn disallow(
    State(state): State<AppState>,
    user: AuthUser,
    Path((id, kind, item)): Path<(String, String, String)>,
) -> Result<Json<Value>, ApiError> {
    let id = kids_profile(&state, &user, &id).await?;
    let (kind, item) = allow_target(&kind, &item)?;
    aether_db::kids::disallow(&state.pool, id.into_uuid(), kind, item).await?;
    state.kids.forget(id.into_uuid());
    Ok(Json(json!({ "allowed": false })))
}

const NOT_FOUND: ApiError = ApiError::NotFound("Profile not found");

/// Management is the main profile's (Q3): a kids or standard profile changes nothing, not even
/// itself.
fn manager(user: &AuthUser) -> Result<(), ApiError> {
    user.require_session()?;
    if user.is_main_profile() {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            "Only the main profile can manage profiles",
        ))
    }
}

/// A profile id from the path; anything else names no profile.
fn profile_id(raw: &str) -> Result<ProfileId, ApiError> {
    raw.parse().map_err(|_| NOT_FOUND)
}

/// The name as stored: trimmed, 1 to 50 characters.
fn name(raw: &str) -> Result<String, ApiError> {
    let trimmed = raw.trim();
    let chars = trimmed.chars().count();
    if chars == 0 || chars > MAX_PROFILE_NAME_CHARS {
        return Err(ApiError::BadRequest(format!(
            "Profile name must be 1 to {MAX_PROFILE_NAME_CHARS} characters"
        )));
    }
    Ok(trimmed.to_owned())
}

/// A kind a client may ask for: kids or standard. Main exists only with its account.
fn kind(kind: ProfileKind) -> Result<core::ProfileKind, ApiError> {
    match kind {
        ProfileKind::Kids => Ok(core::ProfileKind::Kids),
        ProfileKind::Standard => Ok(core::ProfileKind::Standard),
        ProfileKind::Main | ProfileKind::Unknown => {
            Err(ApiError::BadRequest("Invalid profile kind".into()))
        }
    }
}

/// One of the preset keys (Q1), checked here; the database only checks the key's form.
fn avatar(key: Option<String>) -> Result<Option<String>, ApiError> {
    match key {
        Some(key) if !is_avatar_preset(&key) => Err(ApiError::BadRequest("Unknown avatar".into())),
        key => Ok(key),
    }
}

fn refused(error: ProfileError) -> ApiError {
    match error {
        ProfileError::Limit => ApiError::Conflict("Profile limit reached"),
        ProfileError::NameTaken => ApiError::BadRequest("Profile name already taken".into()),
        ProfileError::Main => ApiError::BadRequest("Invalid profile kind".into()),
        ProfileError::NotFound => NOT_FOUND,
        ProfileError::Invalid => ApiError::BadRequest("Invalid profile name or avatar".into()),
    }
}

async fn list(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<ProfilesResponse>, ApiError> {
    let profiles = profiles::list(&state.pool, user.account)
        .await?
        .iter()
        .map(profile_body)
        .collect::<Result<_, _>>()?;
    Ok(Json(ProfilesResponse {
        profiles,
        current: user.profile.into_uuid(),
        max: MAX_PROFILES as u32,
        has_pin: aether_db::users::profile_pin_hash(&state.pool, user.account.into_uuid())
            .await?
            .is_some(),
    }))
}

async fn create(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(body): ApiJson<CreateProfile>,
) -> Result<(StatusCode, Json<Profile>), ApiError> {
    manager(&user)?;
    let new = NewProfile {
        name: name(&body.name)?,
        kind: kind(body.kind)?,
        avatar: avatar(body.avatar)?,
    };
    // A new profile has no settings row: it reads the defaults (Q9).
    let created = profiles::create(&state.pool, user.account, new)
        .await?
        .map_err(refused)?;
    Ok((StatusCode::CREATED, Json(profile_body(&created)?)))
}

async fn update(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
    ApiJson(body): ApiJson<UpdateProfile>,
) -> Result<Json<Profile>, ApiError> {
    manager(&user)?;
    let id = profile_id(&id)?;
    let change = ProfileUpdate {
        name: body.name.as_deref().map(name).transpose()?,
        // `main` is allowed only as a no-op on the main profile; the database layer refuses
        // every change of a main profile's kind and every promotion to main.
        kind: body
            .kind
            .map(|k| match k {
                ProfileKind::Main => Ok(core::ProfileKind::Main),
                other => kind(other),
            })
            .transpose()?,
        avatar: body.avatar.map(avatar).transpose()?,
    };
    let updated = profiles::update(&state.pool, user.account, id, change)
        .await?
        .map_err(refused)?;
    Ok(Json(profile_body(&updated)?))
}

/// Deletes the profile and, by cascade, everything it owns (D-247), then ends its sessions at
/// once: its open event streams and unredeemed tickets. Its access and refresh tokens fail
/// their next lookup (the profile is gone) and its app tokens went with the cascade.
async fn remove(
    State(state): State<AppState>,
    user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    manager(&user)?;
    let id = profile_id(&id)?;
    profiles::delete(&state.pool, user.account, id)
        .await?
        .map_err(|error| match error {
            ProfileError::Main => ApiError::BadRequest("Cannot delete the main profile".into()),
            other => refused(other),
        })?;
    crate::revoke_profile_sessions(&state, id);
    Ok(Json(json!({ "message": "Profile deleted" })))
}

/// The switch body: none, `{}` or `{"pin": ...}`; anything else is 400.
fn switch_body(bytes: &[u8]) -> Result<SwitchProfile, ApiError> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(SwitchProfile::default());
    }
    // An object only: serde would also read a struct from an array (`[]` = no fields).
    match serde_json::from_slice::<Value>(bytes) {
        Ok(object @ Value::Object(_)) => {
            serde_json::from_value(object).map_err(|e| ApiError::Invalid(e.to_string()))
        }
        Ok(_) => Err(ApiError::Invalid("expected a JSON object".into())),
        Err(e) => Err(ApiError::Invalid(e.to_string())),
    }
}

fn api_kind(kind: core::ProfileKind) -> ProfileKind {
    match kind {
        core::ProfileKind::Main => ProfileKind::Main,
        core::ProfileKind::Kids => ProfileKind::Kids,
        core::ProfileKind::Standard => ProfileKind::Standard,
    }
}

/// Verifies `secret` against the argon2 `hash` off the async threads.
async fn verify(state: &AppState, secret: String, hash: String) -> Result<bool, ApiError> {
    Ok(state
        .argon2(move || aether_core::auth::verify_password(&secret, &hash))
        .await?)
}

/// A locked switch (`switch_is_locked`: into main, out of Kids) needs the account's PIN, or its
/// password when it has none (audit A-1, D-249). Attempts count in the sign-in limiter.
async fn unlock(
    state: &AppState,
    ip: std::net::IpAddr,
    user: &AuthUser,
    body: &SwitchProfile,
) -> Result<(), ApiError> {
    let account = user.account.into_uuid();
    let attempt = state
        .login_limit
        .begin(ip, &format!("pin:{account}"), std::time::Instant::now())
        .map_err(|blocked| ApiError::RateLimited {
            retry_after_secs: blocked.retry_after_secs(),
        })?;
    let (secret, hash) = match aether_db::users::profile_pin_hash(&state.pool, account).await? {
        Some(hash) => {
            let Some(pin) = body.pin.clone().filter(|p| !p.is_empty()) else {
                return Err(ApiError::ForbiddenCode {
                    message: "PIN required",
                    code: "PIN_REQUIRED",
                });
            };
            (pin, hash)
        }
        None => {
            let Some(password) = body.password.clone().filter(|p| !p.is_empty()) else {
                return Err(ApiError::ForbiddenCode {
                    message: "Password required",
                    code: "PASSWORD_REQUIRED",
                });
            };
            let found = aether_db::users::find_by_id(&state.pool, account)
                .await?
                .ok_or(NOT_FOUND)?;
            (password, found.password_hash)
        }
    };
    if !verify(state, secret, hash).await? {
        return Err(ApiError::ForbiddenCode {
            message: "Wrong PIN or password",
            code: "WRONG_UNLOCK",
        });
    }
    attempt.success();
    Ok(())
}

/// A token for another profile of the caller's account. A sign-in session moves to it, so its
/// refresh token now refreshes as that profile.
async fn switch(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    user: AuthUser,
    Path(id): Path<String>,
    body: Bytes,
) -> Result<Json<SwitchResponse>, ApiError> {
    // A switch mints a session token: an app token (D-073) or a token without a session
    // (audit quality A-3) must not turn itself into one.
    let sid = user.session_id()?;
    let body = switch_body(&body)?;
    let id = profile_id(&id)?;
    let target = profiles::find(&state.pool, user.account, id)
        .await?
        .ok_or(NOT_FOUND)?;
    if switch_is_locked(api_kind(user.profile_kind), api_kind(target.kind)) {
        unlock(&state, ip, &user, &body).await?;
    }
    if !aether_db::auth_sessions::set_profile(&state.pool, sid, user.account, target.id).await? {
        return Err(ApiError::Unauthorized("Not authenticated"));
    }
    let token = state.jwt.issue_session_access(
        user.account,
        target.id,
        &user.username,
        &user.role,
        user.token_version,
        sid,
    );
    Ok(Json(SwitchResponse {
        token,
        refresh_token: None,
        profile: profile_body(&target)?,
    }))
}

/// Sets or clears the profile PIN; the account password confirms it (main profile only).
async fn set_pin(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    user: AuthUser,
    ApiJson(body): ApiJson<SetProfilePin>,
) -> Result<Json<Value>, ApiError> {
    manager(&user)?;
    if let Some(pin) = &body.pin
        && !is_valid_pin(pin)
    {
        return Err(ApiError::BadRequest("The PIN must be 4 to 8 digits".into()));
    }
    let account = user.account.into_uuid();
    let attempt = state
        .login_limit
        .begin(ip, &format!("pin:{account}"), std::time::Instant::now())
        .map_err(|blocked| ApiError::RateLimited {
            retry_after_secs: blocked.retry_after_secs(),
        })?;
    let found = aether_db::users::find_by_id(&state.pool, account)
        .await?
        .ok_or(NOT_FOUND)?;
    if !verify(&state, body.password, found.password_hash).await? {
        return Err(ApiError::BadRequest("Invalid password".into()));
    }
    attempt.success();
    let hash = match body.pin {
        Some(pin) => Some(
            state
                .argon2(move || aether_core::auth::hash_password(&pin))
                .await?,
        ),
        None => None,
    };
    aether_db::users::set_profile_pin_hash(&state.pool, account, hash.as_deref()).await?;
    Ok(Json(json!({ "hasPin": hash.is_some() })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_body_is_none_empty_or_pin() {
        assert_eq!(switch_body(b"").unwrap(), SwitchProfile::default());
        assert_eq!(switch_body(b" \n").unwrap(), SwitchProfile::default());
        assert_eq!(switch_body(b"{}").unwrap(), SwitchProfile::default());
        assert_eq!(
            switch_body(br#"{"pin":"1"}"#).unwrap().pin.as_deref(),
            Some("1")
        );
        for bad in [
            &br#"{"code":"1"}"#[..],
            br#"{"pin":1}"#,
            b"[]",
            b"{not json",
        ] {
            assert!(
                switch_body(bad).is_err(),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
    }
}
