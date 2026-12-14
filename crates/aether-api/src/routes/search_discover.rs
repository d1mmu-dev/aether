//! `GET /api/search/discover?q=&type=&limit=` (`routes/search.ts:111-270`): cross-source
//! search cached 900 s. Podcasts come from Apple's own search (`searchShows`); the music part
//! (artists/tracks) is empty until M7 (D-209) regardless of `type`.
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
    // Only the podcasts carry AI labels; artists come first, as upstream.
    let (artists, podcasts): (Vec<Value>, Vec<Value>) = payload["results"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .partition(|i| i["type"] == "music");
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
