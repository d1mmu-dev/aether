//! `GET /api/library/albums` and `/albums/:id`.

use aether_db::browse::{self, Sort};
use aether_db::genres;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Paging, album_json, album_with_tracks, parse_id};
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/library/albums", get(list)).route(
        "/library/albums/{id}",
        get(detail).delete(super::delete::album),
    )
}

#[derive(Deserialize)]
struct ListParams {
    #[serde(rename = "artistId")]
    artist_id: Option<String>,
    filter: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    #[serde(flatten)]
    paging: Paging,
}

async fn list(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(params): Query<ListParams>,
) -> Result<Json<Value>, ApiError> {
    let limit = params.paging.limit(500);
    let offset = params.paging.offset();
    let artist: Option<Option<Uuid>> = params
        .artist_id
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(parse_id);
    // A discovery filter, or an artist id that cannot exist, matches nothing.
    let (rows, total) = if params.filter.as_deref() == Some("discovery") || artist == Some(None) {
        (Vec::new(), 0)
    } else {
        let sort = match params.sort_by.as_deref() {
            Some("name-desc") => Sort::NameDesc,
            Some("recent") => Sort::Recent,
            _ => Sort::NameAsc,
        };
        browse::albums(&state.pool, artist.flatten(), sort, limit, offset).await?
    };
    Ok(Json(json!({
        "albums": rows.iter().map(album_json).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "limit": limit,
    })))
}

async fn detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let not_found = || ApiError::NotFound("Album not found");
    let id = parse_id(&id).ok_or_else(not_found)?;
    Ok(Json(album_page(&state, id).await?.ok_or_else(not_found)?))
}

/// The album page's JSON (spec §16.1); `None` when there is no such album. Also the base of
/// the MetadataEditor's answers.
pub(in crate::routes) async fn album_page(
    state: &AppState,
    id: Uuid,
) -> Result<Option<Value>, ApiError> {
    let Some(album) = browse::album(&state.pool, id).await? else {
        return Ok(None);
    };
    let tracks = browse::tracks_of_albums(&state.pool, &[album.id]).await?;
    let effective = genres::effective_for_albums(&state.pool, &[album.id])
        .await?
        .remove(&album.id)
        .unwrap_or_default();
    let mut v = album_with_tracks(&album, &tracks);
    v["genres"] = json!(genres::merged_for_display(&album.user_genres, &effective));
    let listed = aether_db::tracklist::of_album(&state.pool, album.id).await?;
    v["missingTracks"] = json!(missing_tracks(&tracks, listed));
    Ok(Some(v))
}

/// Lowercase letters and digits only: "Giorgio by Moroder" and "giorgio  by moroder!" match.
fn title_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The stored MusicBrainz tracks (D-402) no present track stands for, by recording MBID or
/// title. Nothing when no present track matches any listed one: the list is then likely another
/// album's (a discography title match gone wrong), and greying the whole album would mislead.
fn missing_tracks(
    present: &[aether_db::browse::TrackRow],
    listed: Vec<aether_db::tracklist::Entry>,
) -> Vec<Value> {
    let recordings: std::collections::HashSet<Uuid> =
        present.iter().filter_map(|t| t.recording_mbid).collect();
    let titles: std::collections::HashSet<String> =
        present.iter().map(|t| title_key(&t.title)).collect();
    let owned = |e: &aether_db::tracklist::Entry| {
        e.recording_mbid.is_some_and(|r| recordings.contains(&r))
            || titles.contains(&title_key(&e.title))
    };
    if !listed.iter().any(owned) {
        return Vec::new();
    }
    listed
        .iter()
        .filter(|e| !owned(e))
        .map(|e| {
            // Upstream's `title`, `trackNumber`, `previewUrl` (no previews here), plus the disc
            // and the length.
            json!({
                "title": e.title,
                "trackNumber": e.number,
                "discNumber": e.disc,
                "durationSecs": e.length_secs,
                "previewUrl": null,
            })
        })
        .collect()
}
