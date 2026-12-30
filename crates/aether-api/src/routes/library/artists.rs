//! `GET /api/library/artists`, `/artists/:id` and `/recently-added`.

use aether_db::browse::{self, ArtistRow, Sort};
use aether_db::genres;
use aether_ident::similar;
use axum::extract::{Path, Query, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{Paging, album_with_tracks, parse_id};
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/library/artists", get(list))
        .route(
            "/library/artists/{id}",
            get(detail).delete(super::delete::artist),
        )
        .route("/library/recently-added", get(recently_added))
}

#[derive(Deserialize)]
struct ListParams {
    query: Option<String>,
    filter: Option<String>,
    #[serde(rename = "sortBy")]
    sort_by: Option<String>,
    #[serde(flatten)]
    paging: Paging,
}

/// The value the frontend hands to `getCoverArtUrl`: the artist id when a stored image exists
/// (the cover route serves it by that id, spec §12.6), else null.
fn image(a: &ArtistRow) -> Option<Uuid> {
    a.has_image.then_some(a.id)
}

/// The fields the artist cards read.
pub(in crate::routes) fn artist_json(a: &ArtistRow) -> Value {
    json!({
        "id": a.id,
        "mbid": a.mbid,
        "name": a.name,
        "heroUrl": image(a),
        "coverArt": image(a),
        "albumCount": a.album_count,
        "trackCount": a.track_count,
    })
}

async fn list(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(params): Query<ListParams>,
) -> Result<Json<Value>, ApiError> {
    let limit = params.paging.limit(50);
    let offset = params.paging.offset();
    // Every library artist is "owned"; there is nothing in discovery.
    let (rows, total) = if params.filter.as_deref() == Some("discovery") {
        (Vec::new(), 0)
    } else {
        let sort = match params.sort_by.as_deref() {
            Some("name-desc") => Sort::NameDesc,
            Some("tracks") => Sort::Recent,
            _ => Sort::NameAsc,
        };
        browse::artists(&state.pool, params.query.as_deref(), sort, limit, offset).await?
    };
    let next_cursor = if rows.len() as i64 == limit {
        rows.last().map(|a| a.id)
    } else {
        None
    };
    Ok(Json(json!({
        "artists": rows.iter().map(artist_json).collect::<Vec<_>>(),
        "total": total,
        "offset": offset,
        "limit": limit,
        "nextCursor": next_cursor,
    })))
}

async fn detail(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let not_found = || ApiError::NotFound("Artist not found");
    let id = parse_id(&id).ok_or_else(not_found)?;
    Ok(Json(artist_page(&state, id).await?.ok_or_else(not_found)?))
}

/// The artist page's JSON (spec §16.1), from stored data only; `None` when there is no such
/// artist. Also the base of the MetadataEditor's answers.
pub(in crate::routes) async fn artist_page(
    state: &AppState,
    id: Uuid,
) -> Result<Option<Value>, ApiError> {
    let Some(artist) = browse::artist(&state.pool, id).await? else {
        return Ok(None);
    };
    let albums = browse::artist_albums(&state.pool, artist.id).await?;
    let ids: Vec<Uuid> = albums.iter().map(|a| a.id).collect();
    let tracks = browse::tracks_of_albums(&state.pool, &ids).await?;

    let ids = [artist.id];
    let effective = genres::effective_for_artists(&state.pool, &ids)
        .await?
        .remove(&artist.id)
        .unwrap_or_default();
    let tags = genres::musicbrainz_for_artists(&state.pool, &ids)
        .await?
        .remove(&artist.id)
        .unwrap_or_default();
    // Stored data only: no lookup happens on a page view (spec §12.8, D-113).
    let stored = artist
        .similar
        .as_ref()
        .map(similar::stored_entries)
        .unwrap_or_default();
    let similar_artists = similar::resolve(&state.pool, &stored, similar::PAGE_SIMILAR).await?;

    let mut v = artist_json(&artist);
    v["albums"] = albums
        .iter()
        .map(|a| album_with_tracks(a, &tracks))
        .collect();
    v["image"] = json!(image(&artist));
    // Upstream `getArtistDisplaySummary`: `userSummary ?? summary`.
    v["bio"] = json!(artist.user_bio.as_ref().or(artist.bio.as_ref()));
    v["summary"] = json!(artist.bio);
    v["url"] = Value::Null;
    v["listeners"] = json!(0);
    v["genres"] = json!(genres::merged_for_display(&artist.user_genres, &effective));
    v["tags"] = json!(tags);
    v["topTracks"] = json!([]);
    v["similarArtists"] = json!(similar_artists);
    v["displayName"] = json!(artist.display_name);
    v["userSummary"] = json!(artist.user_bio);
    v["userHeroUrl"] = Value::Null;
    v["userGenres"] = json!(artist.user_genres);
    v["hasUserOverrides"] = json!(artist.has_user_overrides());
    let discography = aether_db::discography::of_artist(&state.pool, artist.id).await?;
    v["availableAlbums"] = json!(available_albums(&albums, discography));
    Ok(Some(v))
}

/// The cover the page shows for an album the library lacks: the Cover Art Archive's front of the
/// release group, through the image proxy (`cover_art::is_release_group_front`).
pub(in crate::routes) fn release_group_front(rg: Uuid) -> String {
    format!("https://coverartarchive.org/release-group/{rg}/front-250")
}

/// The artist's stored MusicBrainz albums and EPs the library does not hold (D-399), in stored
/// order (newest first): not the release group of a library album, nor its title without the
/// edition (upstream `editionlessKey`), so "Album (Deluxe)" on disk hides "Album".
fn available_albums(
    library: &[aether_db::browse::AlbumRow],
    stored: Vec<aether_db::discography::Entry>,
) -> Vec<Value> {
    use aether_ident::text::editionless_key;
    let groups: std::collections::HashSet<Uuid> = library
        .iter()
        .filter_map(|a| a.release_group_mbid)
        .collect();
    let titles: std::collections::HashSet<String> =
        library.iter().map(|a| editionless_key(&a.title)).collect();
    stored
        .into_iter()
        .filter(|e| {
            !groups.contains(&e.release_group_mbid) && !titles.contains(&editionless_key(&e.title))
        })
        .map(|e| {
            let year = e
                .first_release_date
                .as_deref()
                .and_then(|d| d.get(..4))
                .and_then(|y| y.parse::<i32>().ok());
            json!({
                "rgMbid": e.release_group_mbid,
                "title": e.title,
                "type": e.primary_type,
                "year": year,
                "coverUrl": release_group_front(e.release_group_mbid),
            })
        })
        .collect()
}

#[derive(Deserialize)]
struct RecentParams {
    limit: Option<String>,
}

/// Artists by their newest album, one row each, newest first; Various Artists and Unknown
/// Artist name no one and are left out. Upstream `parseLimit(raw, 10, 100)`: `0` and junk take
/// 10, a negative number 1, more than 100 is 100.
async fn recently_added(
    State(state): State<AppState>,
    _user: AuthUser,
    Query(params): Query<RecentParams>,
) -> Result<Json<Value>, ApiError> {
    let wanted = params
        .limit
        .as_deref()
        .and_then(super::parse_int)
        .filter(|n| *n != 0)
        .unwrap_or(10)
        .clamp(1, 100);
    let seen = browse::recent_artists(&state.pool, wanted).await?;
    let mut artists = Vec::new();
    for id in seen {
        if let Some(a) = browse::artist(&state.pool, id).await? {
            let mut v = artist_json(&a);
            v["userHeroUrl"] = Value::Null;
            artists.push(v);
        }
    }
    Ok(Json(json!({ "artists": artists })))
}
