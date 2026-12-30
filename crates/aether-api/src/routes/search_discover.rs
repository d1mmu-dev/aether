//! `GET /api/search/discover?q=&type=&limit=` (`routes/search.ts:111-270`): cross-source
//! search cached 900 s. Podcasts come from Apple's own search (`searchShows`); `type=music`
//! lists MusicBrainz artists (D-403), `type=albums` and `type=songs` its albums and songs
//! (D-410), each marked with what the library holds.
//!
//! An Apple failure answers an empty podcast section without poisoning the cache (upstream's
//! `cacheable = false`), so a later, working request can still populate it.

use std::time::Duration;

use aether_db::http_cache::{self, CacheOutcome};
use aether_net::Outcome;
use axum::extract::{Query, RawQuery, State};
use axum::http::HeaderMap;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::library::parse_int;
use super::podcasts::ai::{AiFilter, label_apple_items};
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::state::AppState;

const DISCOVER_TTL: Duration = Duration::from_secs(900);

pub fn routes() -> Router<AppState> {
    Router::new().route("/search/discover", get(discover))
}

#[derive(Deserialize)]
struct Params {
    q: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    limit: Option<String>,
}

/// `normalizeCacheQuery`: trimmed, lowercased, internal whitespace collapsed to one space.
fn normalize(q: &str) -> String {
    q.trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// One Apple search result mapped to a discover item (`searchShows` map in `routes/search.ts`).
/// Labels are added per request after the cache ([`labelled`]), so a label set later applies.
fn to_item(r: &Value) -> Value {
    let text = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let cover = text("artworkUrl600")
        .filter(|s| !s.is_empty())
        .or_else(|| text("artworkUrl100").filter(|s| !s.is_empty()));
    let genres: Vec<String> = r
        .get("genres")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .filter(|g| *g != "Podcasts")
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    json!({
        "type": "podcast",
        "id": r.get("collectionId").cloned().unwrap_or(Value::Null),
        "name": text("collectionName").unwrap_or_default(),
        "artist": text("artistName").unwrap_or_default(),
        "description": r.get("description").cloned().unwrap_or(Value::Null),
        "coverUrl": cover,
        "feedUrl": text("feedUrl"),
        "genres": genres,
        "categoryIds": aether_podcast::catalog::category_ids_from(r.get("genreIds")),
        "trackCount": r.get("trackCount").cloned().unwrap_or(Value::Null),
        // Kids profiles do not see explicit shows (`crate::kids`).
        "explicit": text("collectionExplicitness").as_deref() == Some("explicit"),
    })
}

/// One MusicBrainz artist as a discover item (upstream's `type: "music"` entry).
fn artist_item(a: &aether_ident::musicbrainz::Artist) -> Value {
    json!({
        "type": "music",
        "id": a.id,
        "mbid": a.id,
        "name": a.name,
        "disambiguation": a.disambiguation,
        "country": a.country,
        "kind": a.kind,
        "url": format!("https://musicbrainz.org/artist/{}", a.id),
        "image": Value::Null,
    })
}

/// The year of a MusicBrainz date.
fn year(date: Option<&str>) -> Option<i32> {
    date.and_then(|d| d.get(..4)).and_then(|y| y.parse().ok())
}

/// A MusicBrainz album as a discover item (D-410).
fn album_item(g: &aether_ident::musicbrainz::FoundGroup) -> Value {
    json!({
        "type": "album",
        "rgMbid": g.id,
        "title": g.title,
        "artist": aether_ident::musicbrainz::credit_text(&g.artist_credit),
        "kind": g.primary_type,
        "year": year(g.first_release_date.as_deref()),
        "coverUrl": super::library::artists::release_group_front(g.id.0),
    })
}

/// A MusicBrainz song as a discover item, on [`musicbrainz::song_release`]'s album (D-410);
/// `None` when it is on no release.
fn song_item(r: &aether_ident::musicbrainz::FoundRecording) -> Option<Value> {
    let release = aether_ident::musicbrainz::song_release(&r.releases)?;
    Some(json!({
        "type": "song",
        "recordingMbid": r.id,
        "title": r.title,
        "artist": aether_ident::musicbrainz::credit_text(&r.artist_credit),
        "album": release.title,
        "rgMbid": release.release_group.id,
        "year": year(release.date.as_deref()),
        "durationSecs": r.length.map(aether_ident::musicbrainz::ms_to_secs),
        "coverUrl": super::library::artists::release_group_front(release.release_group.id.0),
    }))
}

/// Found albums: plain albums, EPs and singles before live, compilations and the like, then
/// the ones with more releases (MusicBrainz has no popularity; a known album has many
/// editions), in MusicBrainz's order otherwise; at most 10.
fn albums(found: &[aether_ident::musicbrainz::FoundGroup]) -> Vec<Value> {
    let mut found: Vec<_> = found.iter().collect();
    found.sort_by_key(|g| {
        (
            !aether_ident::musicbrainz::is_plain_group(
                g.primary_type.as_deref(),
                &g.secondary_types,
            ),
            std::cmp::Reverse(g.releases.len()),
        )
    });
    found.into_iter().take(10).map(album_item).collect()
}

/// A title naming a version: "(remix)", "[live]", " - radio edit".
fn names_a_version(title: &str) -> bool {
    title.contains('(') || title.contains('[') || title.contains(" - ")
}

/// Found songs: plain titles on a plain official release first, then those on more releases
/// (a known recording is on many), in MusicBrainz's order otherwise; one per title and artist
/// (MusicBrainz lists every version), at most 10.
fn songs(found: &[aether_ident::musicbrainz::FoundRecording]) -> Vec<Value> {
    use aether_ident::musicbrainz::is_plain_group;
    let mut found: Vec<_> = found.iter().collect();
    found.sort_by_key(|r| {
        let plain_release = r.releases.iter().any(|x| {
            x.status.as_deref() == Some("Official")
                && is_plain_group(
                    x.release_group.primary_type.as_deref(),
                    &x.release_group.secondary_types,
                )
        });
        (
            names_a_version(&r.title),
            !plain_release,
            std::cmp::Reverse(r.releases.len()),
        )
    });
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter_map(song_item)
        .filter(|s| {
            seen.insert((
                s["title"].as_str().unwrap_or_default().to_lowercase(),
                s["artist"].as_str().unwrap_or_default().to_lowercase(),
            ))
        })
        .take(10)
        .collect()
}

/// Sets `libraryAlbumId` on album items and `libraryTrackId` on song items the library holds
/// (by release group, by recording), after the cache.
async fn with_library_items(state: &AppState, payload: &mut Value) -> Result<(), ApiError> {
    let Some(items) = payload["results"].as_array_mut() else {
        return Ok(());
    };
    let ids = |kind: &str, key: &str| -> Vec<uuid::Uuid> {
        items
            .iter()
            .filter(|i| i["type"] == kind)
            .filter_map(|i| i[key].as_str()?.parse().ok())
            .collect()
    };
    let (groups, recordings) = (ids("album", "rgMbid"), ids("song", "recordingMbid"));
    if groups.is_empty() && recordings.is_empty() {
        return Ok(());
    }
    let albums: std::collections::HashMap<uuid::Uuid, uuid::Uuid> = sqlx::query_as(
        "SELECT DISTINCT ON (release_group_mbid) release_group_mbid, id FROM albums
         WHERE release_group_mbid = ANY($1) ORDER BY release_group_mbid, id",
    )
    .bind(&groups)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .collect();
    let tracks: std::collections::HashMap<uuid::Uuid, uuid::Uuid> = sqlx::query_as(
        "SELECT DISTINCT ON (recording_mbid) recording_mbid, id FROM tracks
         WHERE recording_mbid = ANY($1) AND missing_since IS NULL ORDER BY recording_mbid, id",
    )
    .bind(&recordings)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .collect();
    for item in items.iter_mut() {
        let (map, key, field) = match item["type"].as_str() {
            Some("album") => (&albums, "rgMbid", "libraryAlbumId"),
            Some("song") => (&tracks, "recordingMbid", "libraryTrackId"),
            _ => continue,
        };
        let id: Option<uuid::Uuid> = item[key].as_str().and_then(|m| m.parse().ok());
        item[field] = json!(id.and_then(|m| map.get(&m)));
    }
    Ok(())
}

/// Sets `libraryId` on each artist item whose MBID a library artist has (after the cache, so
/// the library's current state shows).
async fn with_library_ids(state: &AppState, payload: &mut Value) -> Result<(), ApiError> {
    let Some(items) = payload["results"].as_array_mut() else {
        return Ok(());
    };
    let mbids: Vec<uuid::Uuid> = items
        .iter()
        .filter(|i| i["type"] == "music")
        .filter_map(|i| i["mbid"].as_str()?.parse().ok())
        .collect();
    if mbids.is_empty() {
        return Ok(());
    }
    let owned: std::collections::HashMap<uuid::Uuid, uuid::Uuid> = sqlx::query_as::<
        _,
        (uuid::Uuid, uuid::Uuid),
    >(
        "SELECT DISTINCT ON (mbid) mbid, id FROM artists WHERE mbid = ANY($1) ORDER BY mbid, id",
    )
    .bind(&mbids)
    .fetch_all(&state.pool)
    .await?
    .into_iter()
    .collect();
    for item in items.iter_mut().filter(|i| i["type"] == "music") {
        let id = item["mbid"].as_str().and_then(|m| m.parse().ok());
        item["libraryId"] = json!(id.and_then(|m: uuid::Uuid| owned.get(&m)));
    }
    Ok(())
}

/// Labels the podcast results (D-207, spec S3) and applies the AI filter.
async fn labelled(
    state: &AppState,
    mut payload: Value,
    filter: AiFilter,
) -> Result<(HeaderMap, Json<Value>), ApiError> {
    with_library_ids(state, &mut payload).await?;
    with_library_items(state, &mut payload).await?;
    // Only the podcasts carry AI labels; the music comes first, as upstream.
    let (artists, podcasts): (Vec<Value>, Vec<Value>) = payload["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .partition(|i| i["type"] != "podcast");
    let (podcasts, hidden) = label_apple_items(state, &podcasts, "id", filter).await?;
    payload["results"] = json!(artists.into_iter().chain(podcasts).collect::<Vec<_>>());
    Ok((filter.headers(hidden), Json(payload)))
}

async fn discover(
    State(state): State<AppState>,
    user: AuthUser,
    Query(params): Query<Params>,
    RawQuery(raw): RawQuery,
) -> Result<(HeaderMap, Json<Value>), ApiError> {
    let filter = AiFilter::resolve(&state, user.profile, raw.as_deref()).await?;
    // As `/api/search`: each distinct query goes to iTunes and into the cache (audit F-9).
    let q: String = params
        .q
        .as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .take(500)
        .collect();
    if q.is_empty() {
        return Ok((
            filter.headers(0),
            Json(json!({"results": [], "aliasInfo": null})),
        ));
    }
    let limit = params
        .limit
        .as_deref()
        .and_then(parse_int)
        .unwrap_or(20)
        .clamp(1, 50);
    let kind = params.kind.as_deref().unwrap_or("music").to_string();
    let cache_key = format!("search:discover:{kind}:{}:{limit}", normalize(&q));

    if let Ok(Some((CacheOutcome::Answered, body))) = http_cache::get(&state.pool, &cache_key).await
    {
        return labelled(&state, body, filter).await;
    }

    let mut results = Vec::new();
    let mut cacheable = true;
    // Artists from MusicBrainz (D-403; upstream also lists library tracks here, which the
    // library search already shows).
    if kind == "music" || kind == "all" {
        match aether_ident::musicbrainz::discover_artists(&state.net, &q).await {
            Outcome::Answered(found) => results.extend(found.iter().map(artist_item)),
            Outcome::Absent(_) => {}
            _ => cacheable = false,
        }
    }
    // Albums and songs from MusicBrainz (D-410), each its own kind: the page asks them apart,
    // so the artists show first.
    if kind == "albums" {
        match aether_ident::musicbrainz::discover_groups(&state.net, &q).await {
            Outcome::Answered(found) => results.extend(albums(&found)),
            Outcome::Absent(_) => {}
            _ => cacheable = false,
        }
    }
    if kind == "songs" {
        match aether_ident::musicbrainz::discover_recordings(&state.net, &q).await {
            Outcome::Answered(found) => results.extend(songs(&found)),
            Outcome::Absent(_) => {}
            _ => cacheable = false,
        }
    }
    if kind == "podcasts" || kind == "all" {
        match state.podcast_catalog.search(&q, limit as u32).await {
            Ok(items) => results.extend(items.iter().map(to_item)),
            Err(_) => cacheable = false,
        }
    }

    let payload = json!({"results": results, "aliasInfo": Value::Null});
    if cacheable {
        let request = format!("discover {kind} {q}");
        if let Err(e) = http_cache::put(
            &state.pool,
            &cache_key,
            "search_discover",
            &request,
            CacheOutcome::Answered,
            &payload,
            DISCOVER_TTL,
        )
        .await
        {
            tracing::warn!(error = %e, "could not cache a discover search answer");
        }
    }
    labelled(&state, payload, filter).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_known_plain_version_of_a_song_comes_first() {
        let rec = |id: u8, title: &str, releases: usize, status: &str, secondary: &[&str]| {
            let rel = json!({"id": format!("00000000-0000-4000-8000-0000000000{id:02}"), "title": "RAM",
                "status": status, "date": "2013",
                "release-group": {"id": "00000000-0000-4000-8000-000000000099", "primary-type": "Album",
                    "secondary-types": secondary}});
            serde_json::from_value::<aether_ident::musicbrainz::FoundRecording>(json!({
                "id": format!("00000000-0000-4000-8000-0000000001{id:02}"), "title": title,
                "artist-credit": [{"name": "Daft Punk", "joinphrase": " feat. ",
                    "artist": {"id": "00000000-0000-4000-8000-000000000001", "name": "Daft Punk"}},
                    {"name": "Pharrell", "joinphrase": "",
                    "artist": {"id": "00000000-0000-4000-8000-000000000002", "name": "Pharrell"}}],
                "releases": vec![rel; releases]
            }))
            .unwrap()
        };
        let found = [
            rec(1, "Get Lucky (remix)", 9, "Official", &[]),
            rec(2, "Get Lucky", 30, "Official", &["Compilation"]),
            rec(3, "Get Lucky", 2, "Official", &[]),
            rec(4, "Get Lucky", 40, "Official", &[]),
            rec(5, "Get Lucky", 50, "Bootleg", &[]),
        ];
        let titles: Vec<(String, String)> = songs(&found)
            .iter()
            .map(|s| {
                (
                    s["title"].as_str().unwrap().into(),
                    s["recordingMbid"].as_str().unwrap()[34..].into(),
                )
            })
            .collect();
        // One "Get Lucky": the one on most plain official releases; the remix after it.
        assert_eq!(
            titles,
            [
                ("Get Lucky".into(), "04".into()),
                ("Get Lucky (remix)".into(), "01".into())
            ]
        );
        assert_eq!(songs(&found)[0]["artist"], "Daft Punk feat. Pharrell");
    }
}
