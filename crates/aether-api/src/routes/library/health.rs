//! Library health (M15 S4, D-417), admin only:
//! - `GET /api/library/health`: album and song totals and how many have each issue;
//! - `GET /api/library/health/{issue}?offset&limit` (`noCover`, `noLyrics`, `noMbid`, `missing`;
//!   20 per page, at most 100): the albums (or missing songs) behind a number;
//! - `POST /api/library/health/covers/{id}`: queues the album's artist for enrichment, whose run
//!   fills missing album covers. `{queued}`.
//!
//! Unreadable files are counted here and listed by `GET /api/library/unreadable`. Lyrics are
//! fetched by the page through the per-song lyrics route; identification has its own page.

use aether_db::health::{self as db, Issue, Item};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};

use super::{Paging, parse_id};
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 100;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/library/health", get(counts))
        .route("/library/health/{issue}", get(list))
        .route("/library/health/covers/{id}", post(cover))
}

async fn counts(State(state): State<AppState>, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let c = db::counts(&state.pool).await?;
    Ok(Json(json!({
        "albums": c.albums,
        "tracks": c.tracks,
        "tracksWithLyrics": c.tracks_with_lyrics,
        "issues": {
            "noCover": c.no_cover,
            "noLyrics": c.no_lyrics,
            "noMbid": c.no_mbid,
            "missing": c.missing,
            "unreadable": c.unreadable,
        },
    })))
}

fn item_json(issue: Issue, i: &Item) -> Value {
    let mut v = json!({
        "albumId": i.album_id,
        "title": i.title,
        "artist": i.artist,
        "year": i.year,
    });
    if issue == Issue::Missing {
        v["trackId"] = json!(i.track_id);
        v["track"] = json!(i.track);
        v["path"] = json!(i.path);
    } else {
        v["tracks"] = json!(i.tracks);
        v["withLyrics"] = json!(i.with_lyrics);
        v["withoutLyrics"] = json!(i.without_lyrics);
    }
    v
}

async fn list(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(issue): Path<String>,
    Query(paging): Query<Paging>,
) -> Result<Json<Value>, ApiError> {
    let issue = Issue::parse(&issue).ok_or_else(|| {
        ApiError::BadRequest("issue must be noCover, noLyrics, noMbid or missing".into())
    })?;
    let offset = paging.offset();
    let limit = paging.limit(DEFAULT_LIMIT).min(MAX_LIMIT);
    let (total, items) = db::list(&state.pool, issue, offset, limit).await?;
    Ok(Json(json!({
        "issue": issue.id(),
        "total": total,
        "offset": offset,
        "limit": limit,
        "items": items.iter().map(|i| item_json(issue, i)).collect::<Vec<_>>(),
    })))
}

async fn cover(
    State(state): State<AppState>,
    _admin: AdminUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let not_found = || ApiError::NotFound("Album not found");
    let id = parse_id(&id).ok_or_else(not_found)?;
    let queued = db::queue_cover(&state.pool, id)
        .await?
        .ok_or_else(not_found)?;
    Ok(Json(json!({ "queued": queued })))
}
