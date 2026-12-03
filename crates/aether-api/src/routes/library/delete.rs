//! Deleting from the library (M10 S16, D-382), admin only: `DELETE /api/library/{tracks,albums,
//! artists}/{id}?deleteFiles=true|false` queues a `library` job and answers 202 with its id (polled
//! at `/library/scan/status/{jobId}`). Files stay on disk unless `deleteFiles=true`; kept files are
//! excluded from scans until brought back (`GET /library/exclusions`,
//! `POST /library/exclusions/restore {path}`, which queues the file for reading). Upstream always
//! unlinks the files and answers when done.

use aether_db::exclusions;
use aether_db::library::{self, Target};
use aether_library::jobs::{self, DeleteKind};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;

use super::parse_id;
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

/// The upstream message for a delete that would follow a link out of the library.
const LINKED_OUT: &str = "Some of these files are reached through a link out of the library; delete them on disk instead";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/library/exclusions", get(list_exclusions))
        .route("/library/exclusions/restore", post(restore))
}

#[derive(Debug, Deserialize)]
pub struct DeleteQuery {
    #[serde(rename = "deleteFiles", default)]
    delete_files: bool,
}

pub async fn track(
    state: State<AppState>,
    _admin: AdminUser,
    id: Path<String>,
    q: Query<DeleteQuery>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    delete(state, DeleteKind::Track, id, q).await
}

pub async fn album(
    state: State<AppState>,
    _admin: AdminUser,
    id: Path<String>,
    q: Query<DeleteQuery>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    delete(state, DeleteKind::Album, id, q).await
}

pub async fn artist(
    state: State<AppState>,
    _admin: AdminUser,
    id: Path<String>,
    q: Query<DeleteQuery>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    delete(state, DeleteKind::Artist, id, q).await
}

/// The three routes' work, after their admin check.
async fn delete(
    State(state): State<AppState>,
    kind: DeleteKind,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let not_found = || ApiError::NotFound("Not found");
    let id = parse_id(&id).ok_or_else(not_found)?;
    let target: Target = kind.target(id);
    if !library::target_exists(&state.pool, target).await? {
        return Err(not_found());
    }
    let paths = library::target_paths(&state.pool, target).await?;
    if q.delete_files
        && let Some(root) = state.library_root()
    {
        let linked = tokio::task::spawn_blocking(move || {
            paths
                .iter()
                .any(|p| aether_library::scan::symlinked(&root, p))
        })
        .await
        .map_err(anyhow::Error::from)?;
        if linked {
            return Err(ApiError::Conflict(LINKED_OUT));
        }
    }
    let job_id = jobs::enqueue_delete(&state.pool, kind, id, !q.delete_files).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "jobId": job_id, "deleteFiles": q.delete_files })),
    ))
}

async fn list_exclusions(
    State(state): State<AppState>,
    _admin: AdminUser,
) -> Result<Json<Value>, ApiError> {
    let rows = exclusions::list(&state.pool).await?;
    let items: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "path": r.path,
                "title": r.title,
                "artistName": r.artist_name,
                "albumTitle": r.album_title,
                "excludedAt": r.excluded_at.format(&Rfc3339).ok(),
            })
        })
        .collect();
    Ok(Json(json!({ "exclusions": items })))
}

#[derive(Debug, Deserialize)]
pub struct RestoreBody {
    path: String,
}

async fn restore(
    State(state): State<AppState>,
    _admin: AdminUser,
    Json(body): Json<RestoreBody>,
) -> Result<Json<Value>, ApiError> {
    if !exclusions::remove(&state.pool, &body.path).await? {
        return Err(ApiError::NotFound("Not excluded"));
    }
    jobs::enqueue_path(&state.pool, &body.path).await?;
    Ok(Json(json!({ "restored": true })))
}
