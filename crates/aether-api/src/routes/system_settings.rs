use aether_db::settings::{self, SettingsPatch, SystemSettings};
use aether_db::settings_kv::{self, Key, KeyChange, KvSettings};
use aether_ident::fanart::{self, TestResult};
use aether_library::organize::template::{
    DEFAULT_COMPILATION_TEMPLATE, DEFAULT_TEMPLATE, Template,
};
use aether_net::slskd::{SlskdApiKey, SlskdCheck, SlskdUrl};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Map, Value, json};

use crate::auth::{AdminUser, AuthUser};
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::state::AppState;

/// The longest secret (characters, after trimming).
const MAX_SECRET_CHARS: usize = 200;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system-settings", get(show).post(update))
        .route("/system-settings/public-config", get(public_config))
        .route("/system-settings/test-fanart", post(test_fanart))
        .route("/system-settings/test-soulseek", post(test_soulseek))
}

/// `AETHER_PUBLIC_URL` (empty when unset, D-096) and the acquisition capabilities. The general
/// `canAcquire` (upstream's flag for every acquisition flow) stays false: only Soulseek downloads
/// exist here. `canAcquireSoulseek` (D-304) is true only for the admin on the main profile while
/// this process runs the download worker and slskd is enabled with an address (M7 Task 4D).
async fn public_config(
    State(state): State<AppState>,
    user: AuthUser,
) -> Result<Json<Value>, ApiError> {
    let soulseek = if state.slskd_downloads && user.is_admin() {
        let live = aether_db::settings_kv::slskd_connection(&state.pool, &state.cipher).await?;
        live.enabled && live.url.is_some()
    } else {
        false
    };
    Ok(Json(json!({
        "publicUrl": state.public_url.as_deref().unwrap_or(""),
        "canAcquire": false,
        "canAcquireSoulseek": soulseek,
    })))
}

fn body(settings: SystemSettings) -> Json<Value> {
    Json(json!({
        "registrationOpen": settings.registration_open,
        "libraryRoot": settings.library_root,
    }))
}

/// M1's keys plus the key-value settings. Secrets are never returned (D-110).
async fn show(State(state): State<AppState>, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let system = settings::get(&state.pool).await?;
    let kv = state.settings.get().await?;
    let updates = aether_db::update_check::get(&state.pool).await?;
    Ok(Json(json!({
        "registrationOpen": system.registration_open,
        "libraryRoot": system.library_root,
        "fanartEnabled": kv.fanart_enabled,
        "fanartApiKey": "",
        "hasFanartApiKey": kv.fanart_api_key.is_some(),
        "acoustidApiKey": "",
        "hasAcoustidApiKey": kv.acoustid_api_key.is_some(),
        "autoEnrichMetadata": state.identify.enabled(),
        "autoEnrichMetadataLocked": state.identify.locked(),
        "enrichmentConcurrency": kv.enrichment_concurrency,
        "audioAnalyzerWorkers": kv.analysis_workers.unwrap_or(aether_ident::DEFAULT_ANALYSIS_WORKERS),
        "autotagAutoApply": kv.autotag_auto_apply.as_str(),
        "podcastChartCountry": kv.podcast_chart_country,
        // Upstream's switch for the daily update check (M5b Task 17, D-270).
        "updateChecksEnabled": updates.enabled,
        // M7 slskd (D-291): off by default; the key is never returned.
        "soulseekEnabled": kv.soulseek_enabled,
        "slskdUrl": kv.slskd_url.as_deref().unwrap_or(""),
        "slskdApiKey": "",
        "hasSlskdApiKey": kv.slskd_api_key.is_some(),
        // M12 (D-395): remote machine-learning servers and how each answered its last check.
        "machineLearningUrls": kv.machine_learning_urls,
        "machineLearningServers": state.ident_ctx().embedding_runtime.remote_ml.statuses(),
        "machineLearningApiKey": "",
        "hasMachineLearningApiKey": kv.machine_learning_api_key.is_some(),
        // M15 (D-414): the organizer's folder patterns, the default when none is saved.
        "organizerPathTemplate": kv.organizer_path_template.as_deref().unwrap_or(DEFAULT_TEMPLATE),
        "organizerCompilationTemplate": kv
            .organizer_compilation_template
            .as_deref()
            .unwrap_or(DEFAULT_COMPILATION_TEMPLATE),
    })))
}

/// One validated change.
enum Change {
    Secret(Key, Option<String>),
    Plain(Key, Value),
    /// The slskd URL (`None`: untouched, `Some(None)`: cleared) and key, saved together.
    Slskd(Option<Option<String>>, KeyChange),
}

fn invalid(detail: String) -> ApiError {
    ApiError::InvalidSettings(detail)
}

fn secret_change(key: Key, value: &Value) -> Result<Option<Change>, ApiError> {
    match value {
        Value::Null => Ok(Some(Change::Secret(key, None))),
        Value::String(s) => {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            if s.chars().count() > MAX_SECRET_CHARS {
                return Err(invalid(format!("{} is too long", key.name())));
            }
            Ok(Some(Change::Secret(key, Some(s.to_string()))))
        }
        _ => Err(invalid(format!("{} must be a string or null", key.name()))),
    }
}

/// The key half of the slskd pair: `null` clears, blank keeps (not a fresh key), anything else
/// must pass the same `SlskdApiKey` boundary as the connection check.
fn slskd_key_change(value: &Value) -> Result<KeyChange, ApiError> {
    let name = Key::SlskdApiKey.name();
    match value {
        Value::Null => Ok(KeyChange::Clear),
        Value::String(s) if s.trim().is_empty() => Ok(KeyChange::Keep),
        Value::String(s) if s.trim().chars().count() > MAX_SECRET_CHARS => {
            Err(invalid(format!("{name} is too long")))
        }
        Value::String(s) => SlskdApiKey::new(s)
            .map(|k| KeyChange::Set(k.expose().to_string()))
            .ok_or_else(|| invalid(format!("{name} is invalid"))),
        _ => Err(invalid(format!("{name} must be a string or null"))),
    }
}

/// A folder pattern change (D-414): `null`, blank or the default itself deletes the row (back to
/// the default); anything else must parse.
fn template_change(key: Key, value: &Value) -> Result<Change, ApiError> {
    let default = match key {
        Key::OrganizerCompilationTemplate => DEFAULT_COMPILATION_TEMPLATE,
        _ => DEFAULT_TEMPLATE,
    };
    match value {
        Value::Null => Ok(Change::Plain(key, Value::Null)),
        Value::String(s) if s.trim().is_empty() || s.trim() == default => {
            Ok(Change::Plain(key, Value::Null))
        }
        Value::String(s) => {
            let template =
                Template::parse(s).map_err(|e| invalid(format!("{}: {e}", key.name())))?;
            Ok(Change::Plain(key, Value::String(template.to_string())))
        }
        _ => Err(invalid(format!("{} must be a string or null", key.name()))),
    }
}

fn changes(
    fields: &Map<String, Value>,
    locked: bool,
) -> Result<(Option<bool>, Vec<Change>), ApiError> {
    let mut registration_open = None;
    if let Some(v) = fields.get("registrationOpen") {
        registration_open = Some(
            v.as_bool()
                .ok_or_else(|| invalid("registrationOpen must be a boolean".into()))?,
        );
    }
    let mut out = Vec::new();
    let (mut slskd_url, mut slskd_key) = (None, KeyChange::Keep);
    for key in Key::ALL {
        let Some(value) = fields.get(key.name()) else {
            continue;
        };
        match key {
            Key::AcoustidApiKey | Key::FanartApiKey => out.extend(secret_change(key, value)?),
            Key::SlskdApiKey => slskd_key = slskd_key_change(value)?,
            Key::SlskdUrl => {
                slskd_url = Some(match value {
                    Value::Null => None,
                    Value::String(s) if s.trim().is_empty() => None,
                    Value::String(s) => Some(
                        SlskdUrl::parse(s)
                            .map_err(|e| invalid(e.to_string()))?
                            .as_str()
                            .to_string(),
                    ),
                    _ => return Err(invalid(format!("{} must be a string or null", key.name()))),
                })
            }
            Key::FanartEnabled | Key::AutoEnrichMetadata | Key::SoulseekEnabled => {
                if !value.is_boolean() {
                    return Err(invalid(format!("{} must be a boolean", key.name())));
                }
                // Locked by AETHER_IDENTIFY=off, GET reports false whatever is stored, and the
                // frontend posts that back with every save: ignore it so the stored value lives.
                if key == Key::AutoEnrichMetadata && locked && *value == Value::Bool(false) {
                    continue;
                }
                out.push(Change::Plain(key, value.clone()));
            }
            Key::MachineLearningApiKey => {
                let change = secret_change(key, value)?;
                if let Some(Change::Secret(_, Some(k))) = &change {
                    aether_ml::remote::check_api_key(k)
                        .map_err(|e| invalid(format!("{}: {e}", key.name())))?;
                }
                out.extend(change);
            }
            Key::MachineLearningUrls => {
                let urls: Vec<String> = match value {
                    Value::Null => Vec::new(),
                    Value::Array(items) => items
                        .iter()
                        .map(|v| v.as_str().map(str::to_string))
                        .collect::<Option<_>>()
                        .ok_or_else(|| invalid(format!("{} must hold strings", key.name())))?,
                    _ => return Err(invalid(format!("{} must be a list of URLs", key.name()))),
                };
                let urls = aether_ident::remote_ml::parse_urls(&urls).map_err(invalid)?;
                out.push(Change::Plain(key, json!(urls)));
            }
            Key::AnalysisWorkers => match value.as_u64() {
                Some(n)
                    if (1..=aether_db::settings_kv::MAX_ANALYSIS_WORKERS as u64).contains(&n) =>
                {
                    out.push(Change::Plain(key, value.clone()))
                }
                _ => {
                    return Err(invalid(
                        "audioAnalyzerWorkers must be a whole number from 1 to 20".into(),
                    ));
                }
            },
            Key::EnrichmentConcurrency => match value.as_i64() {
                Some(1..=5) => out.push(Change::Plain(key, value.clone())),
                _ => {
                    return Err(invalid(
                        "enrichmentConcurrency must be a whole number from 1 to 5".into(),
                    ));
                }
            },
            Key::AutotagAutoApply => match value.as_str() {
                Some("off" | "db" | "files") => out.push(Change::Plain(key, value.clone())),
                _ => {
                    return Err(invalid(
                        "autotagAutoApply must be one of off, db, files".into(),
                    ));
                }
            },
            Key::OrganizerPathTemplate | Key::OrganizerCompilationTemplate => {
                out.push(template_change(key, value)?);
            }
            Key::PodcastChartCountry => {
                let bad = || invalid(format!("{} must be a two-letter country code", key.name()));
                let country = value
                    .as_str()
                    .and_then(aether_podcast::country::Country::parse)
                    .ok_or_else(bad)?;
                out.push(Change::Plain(key, Value::String(country.to_string())));
            }
        }
    }
    if slskd_url.is_some() || slskd_key != KeyChange::Keep {
        out.push(Change::Slskd(slskd_url, slskd_key));
    }
    Ok((registration_open, out))
}

async fn update(
    State(state): State<AppState>,
    _admin: AdminUser,
    ApiJson(fields): ApiJson<Map<String, Value>>,
) -> Result<Json<Value>, ApiError> {
    // Validate everything first, so a rejected body stores nothing.
    let (registration_open, changes) = changes(&fields, state.identify.locked())?;
    let update_checks = match fields.get("updateChecksEnabled") {
        None => None,
        Some(Value::Bool(on)) => Some(*on),
        Some(_) => return Err(invalid("updateChecksEnabled must be a boolean".into())),
    };
    if let Some(on) = update_checks {
        aether_db::update_check::set_enabled(&state.pool, on).await?;
    }
    let mut switch = None;
    let mut concurrency = None;
    let mut ml_urls = None;
    let mut ml_changed = false;
    // The ML key belongs to the servers it was saved for, as the slskd key (D-291): a new
    // server address without a fresh key drops it, so a changed URL cannot carry it away.
    let known_ml = state.settings.get().await?.machine_learning_urls.clone();
    let new_ml_server = changes.iter().any(|c| match c {
        Change::Plain(Key::MachineLearningUrls, value) => value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|url| !known_ml.iter().any(|known| known == url)),
        _ => false,
    });
    let ml_key_given = changes
        .iter()
        .any(|c| matches!(c, Change::Secret(Key::MachineLearningApiKey, _)));
    if new_ml_server && !ml_key_given {
        settings_kv::set_secret(&state.pool, &state.cipher, Key::MachineLearningApiKey, None)
            .await?;
        ml_changed = true;
    }
    for change in changes {
        match change {
            Change::Secret(key, value) => {
                settings_kv::set_secret(&state.pool, &state.cipher, key, value.as_deref()).await?;
                if key == Key::MachineLearningApiKey {
                    ml_changed = true;
                }
            }
            Change::Slskd(url, key) => {
                let url = url.as_ref().map(Option::as_deref);
                settings_kv::save_slskd(&state.pool, &state.cipher, url, key).await?;
            }
            Change::Plain(key, value) => {
                // `null` (a folder pattern back to its default) deletes the row.
                let stored = (!value.is_null()).then_some(&value);
                settings_kv::set_plain(&state.pool, key, stored).await?;
                if key == Key::AutoEnrichMetadata {
                    switch = value.as_bool();
                }
                if key == Key::EnrichmentConcurrency {
                    concurrency = value.as_u64();
                }
                if key == Key::MachineLearningUrls {
                    ml_urls = serde_json::from_value::<Vec<String>>(value).ok();
                }
            }
        }
    }
    let kv: KvSettings = settings_kv::load(&state.pool, &state.cipher).await?;
    state.settings.replace(kv);
    if let Some(on) = switch {
        let was_on = state.identify.enabled();
        state.identify.set_setting(on);
        // Turning identification on wakes the coordinator (spec §15.3). The settings are
        // already saved, so a failed kick is only logged: `enrich-kick` is the backstop.
        if !was_on
            && state.identify.enabled()
            && let Err(error) = aether_ident::coordinator::kick(&state.pool).await
        {
            tracing::warn!(%error, "could not kick the enrichment coordinator");
        }
    }
    if let Some(n) = concurrency {
        // Validated to 1-5 above.
        state.net.set_concurrency(n as u8);
    }
    if ml_urls.is_some() || ml_changed {
        // Checked before answering, so the next read of the settings shows how each answered.
        let remote = state.ident_ctx().embedding_runtime.remote_ml.clone();
        remote.set_api_key(state.settings.get().await?.machine_learning_api_key.clone());
        if let Some(urls) = ml_urls {
            remote.set_urls(urls);
        }
        remote.check_all().await;
    }
    let patch = SettingsPatch {
        registration_open,
        library_root: None,
    };
    Ok(body(settings::update(&state.pool, patch).await?))
}

/// The key a test-fanart body names: `fanartApiKey` trimmed, or `None` when the body is empty or
/// the field is absent, `null` or blank. A body that is not a JSON object, or a key that is not a
/// string or is too long, is a bare 400: no parser message, which could quote the key, is shown.
fn typed_key(body: &[u8]) -> Result<Option<String>, ApiError> {
    let bad = || ApiError::BadRequest("Invalid request".into());
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
        return Err(bad());
    };
    match fields.get(Key::FanartApiKey.name()) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let s = s.trim();
            if s.chars().count() > MAX_SECRET_CHARS {
                return Err(bad());
            }
            Ok((!s.is_empty()).then(|| s.to_string()))
        }
        Some(_) => Err(bad()),
    }
}

/// `POST /system-settings/test-fanart` (spec §15.2, D-110): asks fanart.tv for The Beatles with
/// the body's key, else the stored one (enabled or not). Never cached; the key is never echoed.
async fn test_fanart(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    let key = match typed_key(&body)? {
        Some(k) => Some(k),
        None => state
            .settings
            .get()
            .await?
            .fanart_api_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(str::to_string),
    };
    let Some(key) = key else {
        return Err(ApiError::BadRequest("API key is required".into()));
    };
    // Checked here as well as in `Net`, so an off switch asks nothing and says why.
    if !state.identify.enabled() {
        return Err(ApiError::Conflict("Outbound lookups are turned off"));
    }
    Ok(match fanart::test_key(&state.net, &key).await {
        TestResult::Ok => Json(json!({
            "success": true,
            "message": "Fanart.tv connection successful",
        }))
        .into_response(),
        TestResult::Rejected => {
            ApiError::BadRequest("Fanart.tv rejected the API key".into()).into_response()
        }
        TestResult::NoAnswer => (
            StatusCode::BAD_GATEWAY,
            Json(json!({ "error": "Fanart.tv did not answer" })),
        )
            .into_response(),
    })
}

/// The fields of a `test-soulseek` body that this slice reads (upstream `systemSettings.ts`
/// `/test-soulseek`: `mode`, `slskdUrl`, `slskdApiKey`; `username`/`password` are p2p-only).
#[derive(Default)]
struct SoulseekProbe {
    mode: Option<String>,
    url: Option<String>,
    key: Option<String>,
}

/// Parses a `test-soulseek` body. Anything but an object of optional strings is a bare 400
/// that quotes nothing; blank strings count as absent.
fn soulseek_probe(body: &[u8]) -> Result<SoulseekProbe, ApiError> {
    let bad = || ApiError::BadRequest("Invalid request".into());
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(SoulseekProbe::default());
    }
    let Ok(Value::Object(fields)) = serde_json::from_slice::<Value>(body) else {
        return Err(bad());
    };
    let text = |name: &str| match fields.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.trim().to_string()).filter(|s| !s.is_empty())),
        Some(_) => Err(bad()),
    };
    Ok(SoulseekProbe {
        mode: text("mode")?,
        url: text("slskdUrl")?,
        key: text(Key::SlskdApiKey.name())?,
    })
}

/// `POST /system-settings/test-soulseek`, slskd mode only (M7 first slice, D-291): asks the
/// body's `slskdUrl`, else the stored one, for `GET /api/v0/application`. The body's key is sent
/// when given; the stored key only to the stored address. Nothing is saved, the integration
/// switch is not required, and no URL, key or slskd text is echoed.
async fn test_soulseek(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    let probe = soulseek_probe(&body)?;
    if probe.mode.as_deref().is_some_and(|m| m != "slskd") {
        return Err(ApiError::BadRequest(
            "Only slskd can be tested for now".into(),
        ));
    }
    let kv = state.settings.get().await?;
    let stored_url = kv
        .slskd_url
        .as_deref()
        .and_then(|u| SlskdUrl::parse(u).ok());
    let url = match probe.url.as_deref() {
        Some(raw) => SlskdUrl::parse(raw).map_err(|e| ApiError::BadRequest(e.to_string()))?,
        None => stored_url
            .clone()
            .ok_or_else(|| ApiError::BadRequest("slskd URL is required".into()))?,
    };
    let key = match probe.key.as_deref() {
        Some(raw) => Some(
            SlskdApiKey::new(raw).ok_or_else(|| ApiError::BadRequest("Invalid request".into()))?,
        ),
        None if stored_url.as_ref() == Some(&url) => {
            kv.slskd_api_key.as_deref().and_then(SlskdApiKey::new)
        }
        None => None,
    };
    let failed = |message: &'static str| ApiError::BadGateway(message).into_response();
    Ok(match state.net.check_slskd(&url, key.as_ref()).await {
        SlskdCheck::Connected => Json(json!({
            "success": true,
            "message": "Connected to slskd",
            "isConnected": true,
        }))
        .into_response(),
        SlskdCheck::NotLoggedIn => failed("slskd is not connected to the Soulseek network"),
        SlskdCheck::Rejected => failed("slskd rejected the API key"),
        SlskdCheck::NoAnswer => failed("slskd did not answer"),
        SlskdCheck::Unexpected => failed("slskd answered unexpectedly"),
        SlskdCheck::Refused | SlskdCheck::Disabled => {
            return Err(ApiError::Conflict("Outbound connections are turned off"));
        }
    })
}
