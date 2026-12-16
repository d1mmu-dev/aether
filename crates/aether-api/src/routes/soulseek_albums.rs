//! `POST /soulseek/albums` (D-401): an admin asks for a missing album; the server searches
//! Soulseek once in the background, picks one folder (`soulseek_album::pick_folder`) and queues
//! its audio files through the same durable downloads as `POST /soulseek/downloads`.
//! `GET /soulseek/albums/{id}` answers where the grab is. Peer names and paths never leave here.
//! With `track`, one song of the album instead (`soulseek_album::pick_file`); `quality`
//! narrows the files (D-404).

use std::time::Duration;

use aether_db::settings_kv;
use aether_db::slskd_downloads::{CreateOutcome, DestRel, NewDownload};
use aether_library::ingest::{FileName, remote_file_name};
use aether_net::slskd::{SearchError, SlskdApiKey, SlskdUrl};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::soulseek_album::{Quality, Status, pick_file, pick_folder};
use crate::state::AppState;

/// A whole album search: peers answer over tens of seconds, the plain search stops at 10.
const DEADLINE: Duration = Duration::from_secs(30);
/// Peers kept for one album search.
const MAX_FILES: usize = 3000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/soulseek/albums", post(grab))
        .route("/soulseek/albums/{id}", get(status))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GrabBody {
    artist: String,
    album: String,
    /// One song of the album instead of the whole album.
    #[serde(default)]
    track: Option<String>,
    #[serde(default)]
    quality: Quality,
}

const DISABLED: &str = "Soulseek downloads are not enabled";

async fn grab(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Json(body): Json<GrabBody>,
) -> Result<Response, ApiError> {
    if !state.slskd_downloads {
        return Err(ApiError::Forbidden(DISABLED));
    }
    let part = |s: &str| {
        FileName::new(s.trim())
            .map_err(|_| ApiError::BadRequest("Invalid artist or album name".into()))
    };
    let (artist, album) = (part(&body.artist)?, part(&body.album)?);
    let track = match body.track.as_deref().map(str::trim) {
        None => None,
        Some(t) if t.is_empty() || t.chars().count() > 200 => {
            return Err(ApiError::BadRequest("Invalid track title".into()));
        }
        Some(t) => Some(t.to_owned()),
    };
    let quality = body.quality;
    let kv = state.settings.get().await?;
    let url = kv
        .soulseek_enabled
        .then(|| {
            kv.slskd_url
                .as_deref()
                .and_then(|u| SlskdUrl::parse(u).ok())
        })
        .flatten()
        .ok_or(ApiError::Forbidden(DISABLED))?;
    let key = kv.slskd_api_key.as_deref().and_then(SlskdApiKey::new);
    let permit = state.net.slskd_search_permit(&url).map_err(|e| match e {
        SearchError::Busy => {
            ApiError::TooManyRequests("Too many Soulseek searches, try again shortly")
        }
        _ => ApiError::Conflict("Outbound connections are turned off"),
    })?;
    let query = format!(
        "{} {}",
        artist.as_str(),
        track.as_deref().unwrap_or(album.as_str())
    );
    let grabs = state.soulseek.grabs.clone();
    let id = grabs.open(user.profile);
    let mut limits = (*state.soulseek.limits).clone();
    limits.deadline = limits.deadline.max(DEADLINE);
    limits.max_files = limits.max_files.max(MAX_FILES);
    let (net, shutdown, pool, cipher) = (
        state.net.clone(),
        state.shutdown.clone(),
        state.pool.clone(),
        state.cipher.clone(),
    );
    let profile = user.profile;
    tokio::spawn(async move {
        let mut answers = Vec::new();
        let end = net
            .search_slskd(
                &permit,
                key.as_ref(),
                &query,
                &limits,
                shutdown.cancelled(),
                |r| answers.push(r),
            )
            .await;
        drop(permit);
        // Outcome kind only: never the query, peers or paths.
        tracing::debug!(?end, peers = answers.len(), "slskd album search ended");
        if end.is_err() && answers.is_empty() {
            grabs.set(id, Status::Failed);
            return;
        }
        let picked = match &track {
            Some(t) => pick_file(&answers, artist.as_str(), t, quality),
            None => pick_folder(&answers, artist.as_str(), album.as_str(), quality),
        };
        let Some(folder) = picked else {
            grabs.set(id, Status::NotFound);
            return;
        };
        let status = match queue(&pool, &cipher, profile, &artist, &album, folder).await {
            Ok((files, skipped, ids)) if files + skipped > 0 => Status::Queued {
                files,
                skipped,
                pending: ids.len(),
                ids,
                done: 0,
                failed: 0,
            },
            Ok(_) => Status::NotFound,
            Err(e) => {
                tracing::warn!(error = %e, "queueing an album grab failed");
                Status::Failed
            }
        };
        grabs.set(id, status);
    });
    Ok((StatusCode::ACCEPTED, Json(json!({ "id": id }))).into_response())
}

/// Queues the folder's files into `<artist>/<album>/`; answers (queued, already held, the
/// downloads of this profile to follow).
async fn queue(
    pool: &sqlx::PgPool,
    cipher: &aether_core::cipher::Cipher,
    profile: aether_core::profile::ProfileId,
    artist: &FileName,
    album: &FileName,
    folder: crate::soulseek_album::Folder,
) -> Result<(usize, usize, Vec<Uuid>), ApiError> {
    let live = settings_kv::slskd_connection(pool, cipher).await?;
    let Some(origin) = live.url.as_deref().filter(|_| live.enabled) else {
        return Err(ApiError::Forbidden(DISABLED));
    };
    let (mut files, mut skipped, mut ids) = (0, 0, Vec::new());
    for f in folder.files {
        let Ok(name) = remote_file_name(&f.filename) else {
            continue;
        };
        let Ok(dest) = DestRel::parse(&format!(
            "{}/{}/{}",
            artist.as_str(),
            album.as_str(),
            name.as_str()
        )) else {
            continue;
        };
        let Ok(new) = NewDownload::new(
            profile,
            origin,
            live.generation,
            &folder.username,
            &f.filename,
            f.size,
            f.size,
            dest,
        ) else {
            continue;
        };
        match aether_library::slskd::enqueue(pool, &new).await {
            Ok(CreateOutcome::Created(id)) => {
                files += 1;
                ids.push(id);
            }
            Ok(CreateOutcome::Existing(id)) => {
                skipped += 1;
                ids.push(id);
            }
            Ok(CreateOutcome::Conflict) => skipped += 1,
            Err(aether_db::slskd_downloads::CreateError::ProfileGone) => {
                return Err(ApiError::Conflict("Profile not found"));
            }
            Err(aether_db::slskd_downloads::CreateError::Db(e)) => return Err(e.into()),
        }
    }
    Ok((files, skipped, ids))
}

async fn status(
    State(state): State<AppState>,
    AdminUser(user): AdminUser,
    Path(id): Path<Uuid>,
) -> Result<Json<Status>, ApiError> {
    let mut status = state
        .soulseek
        .grabs
        .status(id, user.profile)
        .ok_or(ApiError::NotFound("Album request not found or expired"))?;
    if let Status::Queued {
        ids,
        done,
        failed,
        pending,
        ..
    } = &mut status
    {
        // A row gone (pruned once settled) no longer runs.
        let (f, p): (i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE state IN ('failed', 'cancelled')),
                    count(*) FILTER (WHERE state NOT IN ('published', 'published_not_durable', 'failed', 'cancelled'))
             FROM slskd_downloads WHERE id = ANY($1)",
        )
        .bind(&*ids)
        .fetch_one(&state.pool)
        .await?;
        (*failed, *pending) = (f as usize, p as usize);
        *done = ids.len() - *failed - *pending;
    }
    Ok(Json(status))
}
