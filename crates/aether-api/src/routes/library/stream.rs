//! `GET /api/library/tracks/:id/stream?quality=`: the audio itself, with byte ranges, and
//! `GET /api/library/tracks/:id/stream-info?quality=`: which quality that request serves.
//!
//! A thin wrapper over [`crate::media`], which `/rest` shares. Both routes resolve the quality the
//! same way (requested, then [`media::effective_quality`]), so a label matches the bytes.

use aether_api_types::library::StreamInfo;
use aether_core::profile::ProfileId;
use aether_library::transcode::Quality;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;

use super::parse_id;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::media;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/library/tracks/{id}/stream", get(stream))
        .route("/library/tracks/{id}/stream-info", get(stream_info))
}

#[derive(Deserialize)]
struct Params {
    quality: Option<String>,
}

/// `quality` when given; without it the caller profile's `playbackQuality` setting decides, as upstream.
async fn requested_quality(
    state: &AppState,
    profile: ProfileId,
    param: Option<&str>,
) -> Result<Quality, ApiError> {
    match param {
        None => {
            let saved = aether_db::user_settings::get(&state.pool, profile).await?;
            Ok(Quality::parse(&saved.playback_quality).unwrap_or(Quality::Original))
        }
        Some(q) => Quality::parse(q).ok_or_else(|| {
            ApiError::BadRequest("quality must be original, high, medium or low".into())
        }),
    }
}

async fn stream(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<String>,
    Query(params): Query<Params>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let quality = requested_quality(&state, user.profile, params.quality.as_deref()).await?;
    let track_id = parse_id(&id).ok_or_else(|| ApiError::NotFound("Track not found"))?;
    let track = media::resolve_track(&state, track_id).await?;
    Ok(media::serve_track(&state, &track, quality, &headers).await?)
}

async fn stream_info(
    State(state): State<AppState>,
    user: AuthUser,
    UrlPath(id): UrlPath<String>,
    Query(params): Query<Params>,
) -> Result<Json<StreamInfo>, ApiError> {
    let requested = requested_quality(&state, user.profile, params.quality.as_deref()).await?;
    let track_id = parse_id(&id).ok_or_else(|| ApiError::NotFound("Track not found"))?;
    let track = media::resolve_track(&state, track_id).await?;
    // The stream 404s when the file is gone; claim no quality for it either.
    if !tokio::fs::try_exists(&track.source).await.unwrap_or(false) {
        return Err(ApiError::NotFound("Track not available"));
    }
    let (codec, bitrate): (String, Option<i32>) =
        sqlx::query_as("SELECT codec, bitrate FROM tracks WHERE id = $1")
            .bind(track_id)
            .fetch_optional(&state.pool)
            .await?
            .ok_or_else(|| ApiError::NotFound("Track not found"))?;
    let source_format = Some(codec.trim().to_lowercase()).filter(|c| !c.is_empty());
    let source_bitrate = bitrate.filter(|&b| b > 0);
    let quality = media::effective_quality(&state, requested);
    Ok(Json(stream_info_for(
        quality,
        source_format,
        source_bitrate,
    )))
}

fn stream_info_for(
    quality: Quality,
    source_format: Option<String>,
    source_bitrate_kbps: Option<i32>,
) -> StreamInfo {
    // Every quality but the original is an MP3 at a fixed libmp3lame target.
    let (format, bitrate_kbps) = match quality.bitrate_kbps() {
        Some(kbps) => (Some("mp3".to_owned()), i32::try_from(kbps).ok()),
        None => (source_format.clone(), source_bitrate_kbps),
    };
    StreamInfo {
        quality: quality.name().to_owned(),
        transcoded: quality != Quality::Original,
        format,
        bitrate_kbps,
        source_format,
        source_bitrate_kbps,
    }
}
