//! Duplicate songs and albums (M15 S3, D-416), admin only:
//! `GET /api/library/duplicates?kind=tracks|albums&offset&limit` (default `tracks`, 20 groups,
//! at most 100). Each group lists its copies best first and names the one to keep
//! (`suggestedKeep`); deleting a copy goes through the library delete routes (D-382). Upstream has
//! no such page.

use aether_db::duplicates::{self as db, AlbumCopy, Group, TrackCopy};
use axum::extract::{Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::Paging;
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

const DEFAULT_LIMIT: i64 = 20;
const MAX_LIMIT: i64 = 100;

pub fn routes() -> Router<AppState> {
    Router::new().route("/library/duplicates", get(list))
}

#[derive(Debug, Deserialize)]
pub struct Params {
    kind: Option<String>,
    #[serde(flatten)]
    paging: Paging,
}

fn added(ms: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp_nanos(i128::from(ms) * 1_000_000)
        .ok()?
        .format(&Rfc3339)
        .ok()
}

fn track_json(t: &TrackCopy) -> Value {
    json!({
        "id": t.id,
        "title": t.title,
        "artist": t.artist,
        "album": { "id": t.album_id, "title": t.album_title },
        "path": t.path,
        "codec": t.codec,
        "lossless": db::lossless(&t.codec),
        "bitrate": t.bitrate,
        "duration": t.duration_secs,
        "plays": t.plays,
        "addedAt": added(t.added_ms),
    })
}

fn album_json(a: &AlbumCopy) -> Value {
    json!({
        "id": a.id(),
        "albumId": a.album_id,
        "title": a.title,
        "artist": a.artist,
        "year": a.year,
        "folder": a.folder,
        "wholeAlbum": a.whole,
        "trackIds": a.track_ids,
        "tracks": a.track_ids.len(),
        "codecs": a.codecs,
        "lossless": a.lossless(),
        "bitrate": a.bitrate,
        "duration": a.duration_secs,
        "plays": a.plays,
        "addedAt": added(a.added_ms),
    })
}

fn group_json<T>(g: &Group<T>, id: impl Fn(&T) -> Value, member: fn(&T) -> Value) -> Value {
    json!({
        "match": g.matched,
        "suggestedKeep": g.members.first().map(id),
        "members": g.members.iter().map(member).collect::<Vec<_>>(),
    })
}

async fn list(
    State(state): State<AppState>,
    _admin: AdminUser,
    Query(q): Query<Params>,
) -> Result<Json<Value>, ApiError> {
    let offset = q.paging.offset();
    let limit = q.paging.limit(DEFAULT_LIMIT).min(MAX_LIMIT);
    let (kind, total, groups) = match q.kind.as_deref().unwrap_or("tracks") {
        "tracks" => {
            let page = db::tracks(&state.pool, offset, limit).await?;
            let groups: Vec<Value> = page
                .groups
                .iter()
                .map(|g| group_json(g, |t| json!(t.id), track_json))
                .collect();
            ("tracks", page.total, groups)
        }
        "albums" => {
            let page = db::albums(&state.pool, offset, limit).await?;
            let groups: Vec<Value> = page
                .groups
                .iter()
                .map(|g| group_json(g, |a| json!(a.id()), album_json))
                .collect();
            ("albums", page.total, groups)
        }
        _ => {
            return Err(ApiError::BadRequest("kind must be tracks or albums".into()));
        }
    };
    Ok(Json(json!({
        "kind": kind,
        "total": total,
        "offset": offset,
        "limit": limit,
        "groups": groups,
    })))
}
