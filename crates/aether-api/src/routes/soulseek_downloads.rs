//! M7 Task 4D: admin download routes over the durable request/queue boundary (D-300).
//! Admin only (role admin on the main profile) and only while the process registered the
//! `slskd_download` worker: no handlerless enqueue. Nothing here contacts slskd.
//! `POST /soulseek/downloads` stores the request and its queue job, `GET` lists the caller's
//! newest requests (D-304, for reload/recovery), `GET /{id}` reads one,
//! `DELETE` asks to cancel it, `POST .../reconcile` settles a request waiting for a person
//! as failed or cancelled (a publication is never asserted by hand).

use aether_db::settings_kv;
use aether_db::slskd_downloads::{
    self as dl, CancelOutcome, CreateError, CreateOutcome, DestRel, NewDownload, Resolution,
};
use aether_library::ingest::{FileName, remote_file_name};
use axum::body::Bytes;
use axum::extract::{Path, RawQuery, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

/// Largest single file accepted; also the exact byte count the transfer must deliver.
const MAX_DOWNLOAD_BYTES: i64 = 1 << 30;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/soulseek/downloads", post(enqueue).get(recent))
        .route("/soulseek/downloads/{id}", get(show).delete(cancel))
        .route("/soulseek/downloads/{id}/reconcile", post(reconcile))
}

const DISABLED: &str = "Soulseek downloads are not enabled";
/// Requests listed by default and at most (`?limit=1..=50`).
const DEFAULT_LIST: i64 = 20;
const MAX_LIST: i64 = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewBody {
    username: String,
    filename: String,
    size: i64,
    artist: String,
    album: String,
}

fn bad(message: &str) -> ApiError {
    ApiError::BadRequest(message.into())
}

fn parse(body: &[u8]) -> Result<(NewBody, DestRel), ApiError> {
    let b: NewBody = serde_json::from_slice(body).map_err(|_| bad("Invalid download request"))?;
    if b.username.trim().is_empty() {
        return Err(bad("username is required"));
    }
    if !(1..=MAX_DOWNLOAD_BYTES).contains(&b.size) {
        return Err(bad("size is out of range"));
    }
    let file = remote_file_name(&b.filename).map_err(|_| bad("Invalid file name"))?;
    if !aether_library::tags::is_audio(std::path::Path::new(file.as_str())) {
        return Err(bad("Only audio files can be downloaded"));
    }
    let part = |s: &str| FileName::new(s).map_err(|_| bad("Invalid artist or album name"));
    let (artist, album) = (part(&b.artist)?, part(&b.album)?);
    let dest = DestRel::parse(&format!(
        "{}/{}/{}",
        artist.as_str(),
        album.as_str(),
        file.as_str()
    ))
    .map_err(|_| bad("Invalid destination"))?;
    Ok((b, dest))
}

async fn enqueue(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    if !state.slskd_downloads {
        return Err(ApiError::Forbidden(DISABLED));
    }
    let (b, dest) = parse(&body)?;
    let live = settings_kv::slskd_connection(&state.pool, &state.cipher).await?;
    let Some(origin) = live.url.as_deref().filter(|_| live.enabled) else {
        return Err(ApiError::Forbidden(DISABLED));
    };
    let size = u64::try_from(b.size).map_err(|_| bad("size is out of range"))?;
    let new = NewDownload::new(
        user.profile,
        origin,
        live.generation,
        &b.username,
        &b.filename,
        size,
        size,
        dest,
    )
    .map_err(|_| bad("Invalid download request"))?;
    match aether_library::slskd::enqueue(&state.pool, &new).await {
        Ok(CreateOutcome::Created(id)) => {
            Ok((StatusCode::CREATED, Json(json!({ "id": id }))).into_response())
        }
        Ok(CreateOutcome::Existing(id)) => Ok(Json(json!({ "id": id })).into_response()),
        Ok(CreateOutcome::Conflict) => Err(ApiError::Conflict(
            "Another download already holds this file or destination",
        )),
        Err(CreateError::ProfileGone) => Err(ApiError::Conflict("Profile not found")),
        Err(CreateError::Db(e)) => Err(e.into()),
    }
}

/// A request as its owner sees it: state only, no remote user, address, transfer id or checksum.
fn view(row: dl::Download) -> Value {
    json!({
        "id": row.id,
        "state": row.state.as_str(),
        "cancelRequested": row.cancel_requested,
        "failureReason": row.failure_reason,
        "reconcileReason": row.reconcile_reason,
        "expectedSize": row.expected_size,
        "destination": row.dest_rel,
        "receiptBytes": row.receipt.map(|r| r.bytes),
    })
}

async fn show(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Value>, ApiError> {
    let row = dl::get_owned(&state.pool, user.profile, id)
        .await?
        .ok_or(ApiError::NotFound("Download not found"))?;
    Ok(Json(view(row)))
}

/// `?limit=` (1..=50, default 20); any other query text is refused.
fn list_limit(query: Option<&str>) -> Result<i64, ApiError> {
    let invalid = || bad("limit must be a whole number from 1 to 50");
    match query.filter(|q| !q.is_empty()) {
        None => Ok(DEFAULT_LIST),
        Some(q) => q
            .strip_prefix("limit=")
            .and_then(|n| n.parse::<i64>().ok())
            .filter(|n| (1..=MAX_LIST).contains(n))
            .ok_or_else(invalid),
    }
}

/// The caller's newest requests, newest first (the profile's own rows only).
async fn recent(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    RawQuery(query): RawQuery,
) -> Result<Json<Value>, ApiError> {
    let limit = list_limit(query.as_deref())?;
    let rows = dl::recent_owned(&state.pool, user.profile, limit).await?;
    Ok(Json(
        json!({ "downloads": rows.into_iter().map(view).collect::<Vec<_>>() }),
    ))
}

async fn cancel(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<Response, ApiError> {
    match dl::request_cancel(&state.pool, user.profile, id).await? {
        CancelOutcome::Cancelled => Ok(Json(json!({ "state": "cancelled" })).into_response()),
        CancelOutcome::Requested => {
            Ok((StatusCode::ACCEPTED, Json(json!({ "state": "cancelling" }))).into_response())
        }
        CancelOutcome::AlreadyFinished => Err(ApiError::Conflict("Download already finished")),
        CancelOutcome::NotFound => Err(ApiError::NotFound("Download not found")),
    }
}

async fn reconcile(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<Uuid>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let value: Value = serde_json::from_slice(&body).map_err(|_| bad("Invalid resolution"))?;
    let resolution = match value["resolution"].as_str() {
        Some("failed") => Resolution::Failed,
        Some("cancelled") => Resolution::Cancelled,
        _ => return Err(bad("resolution must be \"failed\" or \"cancelled\"")),
    };
    // Own requests only, then the state-guarded settle.
    dl::get_owned(&state.pool, user.profile, id)
        .await?
        .ok_or(ApiError::NotFound("Download not found"))?;
    if !dl::resolve(&state.pool, id, resolution).await? {
        return Err(ApiError::Conflict(
            "Download is not waiting for reconciliation",
        ));
    }
    Ok(Json(json!({ "ok": true })))
}
