//! `/api/settings` (upstream `routes/settings.ts`): the signed-in user's own settings.
//!
//! `POST /settings/cleanup-stale-jobs` is not ported (no job-queue maintenance yet).

use aether_api_types::equalizer::Equalizer;
use aether_core::profile::AccountId;
use aether_db::user_settings::{self, Patch, UI_LOCALES, UI_THEMES, UserSettings};
use aether_podcast::country::Country;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/settings", get(read).post(save))
        .route("/settings/equalizer", get(equalizer).put(save_equalizer))
}

/// aether-only (D-418): the profile's equalizer, off and flat until it saves one.
async fn equalizer(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Equalizer>, ApiError> {
    Ok(Json(
        aether_db::equalizer::get(&state.pool, user.profile).await?,
    ))
}

/// Replaces the profile's equalizer with a complete one (every band) and answers what is stored.
async fn save_equalizer(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(eq): ApiJson<Equalizer>,
) -> Result<Json<Equalizer>, ApiError> {
    let gains = eq.gains().map_err(|m| ApiError::BadRequest(m.into()))?;
    let custom = eq
        .custom_gains()
        .map_err(|m| ApiError::BadRequest(m.into()))?;
    aether_db::equalizer::put(&state.pool, user.profile, &eq, gains, custom).await?;
    Ok(Json(
        aether_db::equalizer::get(&state.pool, user.profile).await?,
    ))
}

/// `hasListenbrainzToken` and `liveSharingAvailable` are always false in aether (D-103).
/// `userId` is the account (D-242), whichever of its profiles the settings belong to.
/// `userId` stays the account (upstream's key); `profileId` names the profile whose settings
/// they are (D-242).
/// `podcastChartCountry` is the profile's own choice (`null`: none); `podcastChartCountryDefault`
/// is the server-wide country that applies without one (D-319).
fn settings_json(s: &UserSettings, account: AccountId, chart_default: Country) -> Value {
    json!({
        "userId": account,
        "profileId": s.profile_id,
        "playbackQuality": s.playback_quality,
        "wifiOnly": s.wifi_only,
        "offlineEnabled": s.offline_enabled,
        "maxCacheSizeMb": s.max_cache_size_mb,
        "shareLiveListening": s.share_live_listening,
        "podcastAiContent": s.podcast_ai_filter,
        "uiLocale": s.ui_locale,
        "uiTheme": s.ui_theme,
        "podcastChartCountry": s.podcast_chart_country,
        "podcastChartCountryDefault": chart_default.as_str(),
        "hasListenbrainzToken": false,
        "liveSharingAvailable": false,
    })
}

async fn read(State(state): State<AppState>, user: AuthUser) -> Result<Json<Value>, ApiError> {
    let s = user_settings::get(&state.pool, user.profile).await?;
    let chart_default = state.podcast_catalog.chart_country().await;
    Ok(Json(settings_json(&s, user.account, chart_default)))
}

fn issue(path: &str, message: &str) -> Value {
    json!({ "path": [path], "message": message })
}

/// Validates like upstream's zod schema: a field that is present must have the right type
/// (`null` counts as present for everything but the ignored `listenbrainzToken`); unknown keys
/// are ignored. Returns every failure, not just the first.
fn parse(body: &Value) -> Result<Patch, Vec<Value>> {
    let Some(obj) = body.as_object() else {
        return Err(vec![json!({ "path": [], "message": "Expected object" })]);
    };
    let mut patch = Patch::default();
    let mut issues = Vec::new();

    match obj.get("playbackQuality") {
        None => {}
        Some(Value::String(q)) if matches!(q.as_str(), "original" | "high" | "medium" | "low") => {
            patch.playback_quality = Some(q.clone());
        }
        Some(_) => issues.push(issue(
            "playbackQuality",
            "Invalid enum value. Expected 'original' | 'high' | 'medium' | 'low'",
        )),
    }
    for (key, slot) in [
        ("wifiOnly", &mut patch.wifi_only),
        ("offlineEnabled", &mut patch.offline_enabled),
        ("shareLiveListening", &mut patch.share_live_listening),
    ] {
        match obj.get(key) {
            None => {}
            Some(Value::Bool(b)) => *slot = Some(*b),
            Some(_) => issues.push(issue(key, "Expected boolean")),
        }
    }
    match obj.get("maxCacheSizeMb") {
        None => {}
        Some(Value::Number(n)) => {
            let whole = n
                .as_i64()
                .or_else(|| n.as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64));
            match whole {
                Some(v) if (0..=i64::from(i32::MAX)).contains(&v) => {
                    patch.max_cache_size_mb = Some(v as i32);
                }
                Some(v) if v < 0 => issues.push(issue(
                    "maxCacheSizeMb",
                    "Number must be greater than or equal to 0",
                )),
                Some(_) => issues.push(issue("maxCacheSizeMb", "Number is too large")),
                None => issues.push(issue("maxCacheSizeMb", "Expected integer, received float")),
            }
        }
        Some(_) => issues.push(issue("maxCacheSizeMb", "Expected number")),
    }
    // aether-only (D-207): whether podcast lists hide AI-labelled content.
    match obj.get("podcastAiContent") {
        None => {}
        Some(Value::String(v)) if v == "hide" || v == "show" => {
            patch.podcast_ai_filter = Some(v.clone());
        }
        Some(_) => issues.push(issue(
            "podcastAiContent",
            "podcastAiContent must be hide or show",
        )),
    }
    // aether-only (D-287): interface language and theme of this profile; `null` clears the choice.
    for (key, allowed, slot) in [
        ("uiLocale", &UI_LOCALES[..], &mut patch.ui_locale),
        ("uiTheme", &UI_THEMES[..], &mut patch.ui_theme),
    ] {
        match obj.get(key) {
            None => {}
            Some(Value::Null) => *slot = Some(None),
            Some(Value::String(v)) if allowed.contains(&v.as_str()) => {
                *slot = Some(Some(v.clone()))
            }
            Some(_) => issues.push(issue(
                key,
                &format!("{key} must be null or one of: {}", allowed.join(", ")),
            )),
        }
    }
    // aether-only (D-319): this profile's podcast chart country, trimmed and lowercased; `null`
    // returns the profile to the server-wide one.
    match obj.get("podcastChartCountry") {
        None => {}
        Some(Value::Null) => patch.podcast_chart_country = Some(None),
        Some(v) => match v.as_str().and_then(Country::parse) {
            Some(country) => patch.podcast_chart_country = Some(Some(country.to_string())),
            None => issues.push(issue(
                "podcastChartCountry",
                "podcastChartCountry must be null or a two-letter country code",
            )),
        },
    }
    // `listenbrainzToken` is accepted (string or null) and ignored (D-103); anything else is
    // still a type error, as upstream.
    match obj.get("listenbrainzToken") {
        None | Some(Value::Null) => {}
        Some(Value::String(s)) if !s.is_empty() => {}
        Some(Value::String(_)) => issues.push(issue(
            "listenbrainzToken",
            "String must contain at least 1 character(s)",
        )),
        Some(_) => issues.push(issue("listenbrainzToken", "Expected string")),
    }

    if issues.is_empty() {
        Ok(patch)
    } else {
        Err(issues)
    }
}

async fn save(
    State(state): State<AppState>,
    user: AuthUser,
    ApiJson(body): ApiJson<Value>,
) -> Result<Json<Value>, ApiError> {
    let patch = parse(&body).map_err(|details| ApiError::InvalidWithDetails {
        message: "Invalid settings".into(),
        details,
    })?;
    let s = user_settings::upsert(&state.pool, user.profile, patch).await?;
    let chart_default = state.podcast_catalog.chart_country().await;
    Ok(Json(settings_json(&s, user.account, chart_default)))
}
