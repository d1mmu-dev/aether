//! `GET /api/discover/artists/{mbid}` (D-403): an artist found by the search, library or not:
//! its MusicBrainz albums and EPs (the artist page's filter, `discography::shown`), newest
//! first, each with the library album that holds it. Asked on the page view, unlike the library
//! pages (D-113): the person asked for an artist the hub may know nothing about. MusicBrainz
//! answers are cached by the client (source TTL), so a second view asks nothing.
//!
//! `GET /api/discover/albums/{rgMbid}` (D-406): one of those albums with its tracklist (the
//! group's earliest official release, `choose_release`), for the page that grabs songs from it.

use aether_ident::Mbid;
use aether_ident::musicbrainz;
use aether_net::Outcome;
use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/discover/artists/{mbid}", get(artist))
        .route("/discover/albums/{mbid}", get(album))
}

fn not_found_or_unavailable<T>(answer: Outcome<T>, what: &'static str) -> Result<T, ApiError> {
    match answer {
        Outcome::Answered(a) => Ok(a),
        Outcome::Absent(_) => Err(ApiError::NotFound(what)),
        _ => Err(ApiError::BadGateway(
            "MusicBrainz did not answer, try again shortly",
        )),
    }
}

/// The library artist with this MBID.
async fn library_artist(state: &AppState, mbid: Uuid) -> Result<Option<Uuid>, ApiError> {
    Ok(
        sqlx::query_scalar("SELECT id FROM artists WHERE mbid = $1 ORDER BY id LIMIT 1")
            .bind(mbid)
            .fetch_optional(&state.pool)
            .await?,
    )
}

/// The artist's library albums with at least one present track: (id, title, release group).
async fn owned_albums(
    state: &AppState,
    artist: Option<Uuid>,
) -> Result<Vec<(Uuid, String, Option<Uuid>)>, ApiError> {
    let Some(artist) = artist else {
        return Ok(Vec::new());
    };
    Ok(sqlx::query_as(
        "SELECT al.id, al.title, al.release_group_mbid FROM albums al
         WHERE al.artist_id = $1
           AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.missing_since IS NULL)",
    )
    .bind(artist)
    .fetch_all(&state.pool)
    .await?)
}

/// The owned album holding release group `rg` titled `title`: the same group, or the same title
/// without its edition.
fn held(owned: &[(Uuid, String, Option<Uuid>)], rg: Uuid, title: &str) -> Option<Uuid> {
    let k = aether_ident::text::editionless_key(title);
    owned
        .iter()
        .find(|(_, t, g)| *g == Some(rg) || aether_ident::text::editionless_key(t) == k)
        .map(|(id, _, _)| *id)
}

fn year(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

async fn album(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(mbid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    const NOT_FOUND: &str = "Album not found";
    let id = Uuid::parse_str(&mbid).map_err(|_| ApiError::NotFound(NOT_FOUND))?;
    let group = not_found_or_unavailable(
        musicbrainz::discover_release_group(&state.net, Mbid(id)).await,
        NOT_FOUND,
    )?;
    let tracks: Vec<Value> = match musicbrainz::choose_release(&group.releases) {
        Some(r) => match musicbrainz::discover_release(&state.net, r.id).await {
            Outcome::Answered(release) => release
                .media
                .iter()
                .flat_map(|m| {
                    m.tracks.iter().map(move |t| {
                        json!({
                            "discNumber": m.position.max(1),
                            "trackNumber": t.position,
                            "title": if t.title.is_empty() { &t.recording.title } else { &t.title },
                            "durationSecs": t.length.map(musicbrainz::ms_to_secs),
                        })
                    })
                })
                .collect(),
            Outcome::Absent(_) => Vec::new(),
            other => not_found_or_unavailable(other.map(|_| Vec::new()), NOT_FOUND)?,
        },
        None => Vec::new(),
    };
    let lead = group.artist_credit.first().map(|c| &c.artist);
    let library_artist = match lead {
        Some(a) => library_artist(&state, a.id.0).await?,
        None => None,
    };
    let owned = owned_albums(&state, library_artist).await?;
    Ok(Json(json!({
        "rgMbid": group.id,
        "title": group.title,
        "type": group.primary_type,
        "year": year(group.first_release_date.as_deref()),
        "coverUrl": super::library::artists::release_group_front(id),
        "credit": musicbrainz::credit_names(&group.artist_credit).join(", "),
        "artist": lead.map(|a| json!({"mbid": a.id, "name": a.name, "libraryId": library_artist})),
        "libraryAlbumId": held(&owned, id, &group.title),
        "tracks": tracks,
    })))
}

async fn artist(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(mbid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    const NOT_FOUND: &str = "Artist not found";
    let id = Uuid::parse_str(&mbid).map_err(|_| ApiError::NotFound(NOT_FOUND))?;
    let found = not_found_or_unavailable(
        musicbrainz::discover_artist(&state.net, Mbid(id)).await,
        NOT_FOUND,
    )?;
    let groups = match musicbrainz::discover_release_groups(&state.net, Mbid(id)).await {
        Outcome::Absent(_) => Vec::new(),
        other => not_found_or_unavailable(other, NOT_FOUND)?,
    };
    let mut shown = aether_ident::discography::shown(groups);
    shown.sort_by(|a, b| {
        b.first_release_date
            .cmp(&a.first_release_date)
            .then_with(|| a.title.cmp(&b.title))
    });

    let library = library_artist(&state, id).await?;
    let owned = owned_albums(&state, library).await?;
    let albums: Vec<Value> = shown
        .into_iter()
        .map(|e| {
            json!({
                "rgMbid": e.release_group_mbid,
                "title": e.title,
                "type": e.primary_type,
                "year": year(e.first_release_date.as_deref()),
                "coverUrl": super::library::artists::release_group_front(e.release_group_mbid),
                "libraryAlbumId": held(&owned, e.release_group_mbid, &e.title),
            })
        })
        .collect();
    Ok(Json(json!({
        "mbid": found.id,
        "name": found.name,
        "disambiguation": found.disambiguation,
        "country": found.country,
        "kind": found.kind,
        "libraryId": library,
        "albums": albums,
    })))
}
