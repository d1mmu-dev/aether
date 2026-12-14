//! `GET /api/discover/artists/{mbid}` (D-403): an artist found by the search, library or not:
//! its MusicBrainz albums and EPs (the artist page's filter, `discography::shown`), newest
//! first, each with the library album that holds it. Asked on the page view, unlike the library
//! pages (D-113): the person asked for an artist the hub may know nothing about. MusicBrainz
//! answers are cached by the client (source TTL), so a second view asks nothing.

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
    Router::new().route("/discover/artists/{mbid}", get(artist))
}

async fn artist(
    State(state): State<AppState>,
    _user: AuthUser,
    Path(mbid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let not_found = || ApiError::NotFound("Artist not found");
    let id = Uuid::parse_str(&mbid).map_err(|_| not_found())?;
    let unavailable = || ApiError::BadGateway("MusicBrainz did not answer, try again shortly");
    let found = match musicbrainz::discover_artist(&state.net, Mbid(id)).await {
        Outcome::Answered(a) => a,
        Outcome::Absent(_) => return Err(not_found()),
        _ => return Err(unavailable()),
    };
    let groups = match musicbrainz::discover_release_groups(&state.net, Mbid(id)).await {
        Outcome::Answered(g) => g,
        Outcome::Absent(_) => Vec::new(),
        _ => return Err(unavailable()),
    };
    let mut shown = aether_ident::discography::shown(groups);
    shown.sort_by(|a, b| {
        b.first_release_date
            .cmp(&a.first_release_date)
            .then_with(|| a.title.cmp(&b.title))
    });

    let library: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM artists WHERE mbid = $1 ORDER BY id LIMIT 1")
            .bind(id)
            .fetch_optional(&state.pool)
            .await?;
    let owned: Vec<(Uuid, String, Option<Uuid>)> = match library {
        Some(artist) => sqlx::query_as(
            "SELECT al.id, al.title, al.release_group_mbid FROM albums al
             WHERE al.artist_id = $1
               AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.missing_since IS NULL)",
        )
        .bind(artist)
        .fetch_all(&state.pool)
        .await?,
        None => Vec::new(),
    };
    let key = aether_ident::text::editionless_key;
    let held = |rg: Uuid, title: &str| {
        let k = key(title);
        owned
            .iter()
            .find(|(_, t, g)| *g == Some(rg) || key(t) == k)
            .map(|(id, _, _)| *id)
    };
    let albums: Vec<Value> = shown
        .into_iter()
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
                "coverUrl": super::library::artists::release_group_front(e.release_group_mbid),
                "libraryAlbumId": held(e.release_group_mbid, &e.title),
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
