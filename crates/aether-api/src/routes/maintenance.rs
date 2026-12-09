//! Library maintenance for administrators (M10 S16): clearing rebuildable caches (upstream
//! `POST /system-settings/clear-caches`, D-383), the analysis worker count (upstream
//! `GET`/`PUT /analysis/workers`, D-253) and the files the scanner could not read (upstream's
//! corrupt-tracks list, D-383).

use aether_db::settings_kv::{self, Key, MAX_ANALYSIS_WORKERS};
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/system-settings/clear-caches", post(clear_caches))
        .route("/analysis/workers", get(get_workers).put(put_workers))
        .route("/library/unreadable", get(unreadable))
        .route("/library/unreadable/retry", post(retry))
}

/// Deletes the outbound response cache (MusicBrainz, AcoustID, fanart.tv, Deezer and the
/// rest: refetched when next needed; source pauses stay) and the transcode cache files.
async fn clear_caches(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Value>, ApiError> {
    let responses = sqlx::query!("DELETE FROM http_cache")
        .execute(&state.pool)
        .await?
        .rows_affected();
    let mut transcodes = 0_u64;
    if let Some(dir) = state.data_dir.as_ref().map(|d| d.join("transcode")) {
        transcodes = tokio::task::spawn_blocking(move || {
            let mut n = 0;
            for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                // A `.part` file belongs to a transcode still running (audit C-7).
                let running = entry.file_name().to_string_lossy().ends_with(".part");
                if !running
                    && entry.file_type().is_ok_and(|t| t.is_file())
                    && std::fs::remove_file(entry.path()).is_ok()
                {
                    n += 1;
                }
            }
            n
        })
        .await
        .map_err(anyhow::Error::from)?;
    }
    let total = responses + transcodes;
    Ok(Json(json!({
        "success": true,
        "message": if total == 0 { "No cache entries to clear".to_string() } else { format!("Cleared {total} cache entries") },
        "clearedKeys": total,
        "responses": responses,
        "transcodes": transcodes,
    })))
}

fn cores() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// `workers`: the stored count (else the default), `running`: what this process started with,
/// `fromEnvironment`: `AETHER_ANALYSIS_WORKERS` decides instead, `maxWorkers`: the cores, at most 20.
async fn get_workers(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Value>, ApiError> {
    let kv = state.settings.get().await?;
    Ok(Json(workers_json(&state, kv.analysis_workers)))
}

fn workers_json(state: &AppState, stored: Option<usize>) -> Value {
    let running = state.ident.as_ref().map(|i| i.config.analysis.workers);
    let from_environment =
        std::env::var("AETHER_ANALYSIS_WORKERS").is_ok_and(|v| !v.trim().is_empty());
    // With the environment deciding, the count shown is the one running, not a stored one it overrides.
    let shown = match (from_environment, running) {
        (true, Some(n)) => n,
        _ => stored.unwrap_or(aether_ident::DEFAULT_ANALYSIS_WORKERS),
    };
    json!({
        "workers": shown,
        "running": running,
        "fromEnvironment": from_environment,
        "maxWorkers": cores().min(MAX_ANALYSIS_WORKERS),
    })
}

#[derive(Debug, Deserialize)]
struct WorkersBody {
    workers: Value,
}

async fn put_workers(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(body): Json<WorkersBody>,
) -> Result<Json<Value>, ApiError> {
    let max = cores().min(MAX_ANALYSIS_WORKERS) as u64;
    let n = body
        .workers
        .as_u64()
        .filter(|n| (1..=max).contains(n))
        .ok_or_else(|| {
            ApiError::BadRequest(format!("workers must be a whole number from 1 to {max}"))
        })?;
    settings_kv::set_plain(&state.pool, Key::AnalysisWorkers, Some(&json!(n))).await?;
    let kv = settings_kv::load(&state.pool, &state.cipher).await?;
    state.settings.replace(kv);
    Ok(Json(workers_json(&state, Some(n as usize))))
}

async fn unreadable(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Value>, ApiError> {
    let rows = aether_db::unreadable::list(&state.pool).await?;
    let files: Vec<Value> = rows
        .iter()
        .map(|r| json!({"path": r.path, "reason": r.reason, "seenAt": r.seen_at.format(&Rfc3339).ok()}))
        .collect();
    Ok(Json(json!({ "count": files.len(), "files": files })))
}

#[derive(Debug, Deserialize)]
struct RetryBody {
    path: String,
}

/// Queues the file to be read again; its row goes or stays with the outcome.
async fn retry(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(body): Json<RetryBody>,
) -> Result<Json<Value>, ApiError> {
    let job = aether_library::jobs::enqueue_path(&state.pool, &body.path).await?;
    Ok(Json(json!({ "queued": job.is_some() })))
}
