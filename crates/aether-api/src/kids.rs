//! What a kids profile sees (D-246 follow-up, owner decision 2026-12-10): explicit music and
//! podcasts are hidden, and with approvals only approved artists, albums and playlists show.
//!
//! Enforced in one place for every route, present and future: a layer on `/api` (and the same
//! for `/rest`) answers 404 when the request names a hidden id, and drops hidden entries from
//! the lists of a JSON answer. The handlers stay unaware. List totals still count hidden rows.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::Value;
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::AppState;

/// How long a profile's hidden set is reused; an approval change drops it at once.
const FRESH: Duration = Duration::from_secs(30);
/// JSON answers larger than this pass unfiltered (none is near it).
const MAX_FILTERED_BYTES: usize = 64 * 1024 * 1024;

/// The ids a kids profile may not see ([`aether_db::kids::hidden`]); also a set of profiles.
pub type Hidden = Arc<HashSet<Uuid>>;

/// Hidden sets per kids profile, for [`FRESH`].
#[derive(Clone, Default)]
pub struct KidsCache {
    hidden: Arc<Mutex<HashMap<Uuid, (Instant, Hidden)>>>,
    kids: Arc<Mutex<Option<(Instant, Hidden)>>>,
}

impl KidsCache {
    /// Whether `profile` is a kids profile (all of them read at most every [`FRESH`]). A failed
    /// read counts as not: this only decides whether conditional headers are dropped.
    pub async fn is_kids(&self, pool: &sqlx::PgPool, profile: Uuid) -> bool {
        let known = self.kids.lock().expect("kids cache").clone();
        let set = match known {
            Some((at, set)) if at.elapsed() < FRESH => set,
            _ => {
                let Ok(ids) =
                    sqlx::query_scalar::<_, Uuid>("SELECT id FROM profiles WHERE kind = 'kids'")
                        .fetch_all(pool)
                        .await
                else {
                    return false;
                };
                let set = Arc::new(ids.into_iter().collect::<HashSet<_>>());
                *self.kids.lock().expect("kids cache") = Some((Instant::now(), set.clone()));
                set
            }
        };
        set.contains(&profile)
    }

    pub async fn hidden(&self, pool: &sqlx::PgPool, profile: Uuid) -> sqlx::Result<Hidden> {
        if let Some((at, set)) = self.hidden.lock().expect("kids cache").get(&profile)
            && at.elapsed() < FRESH
        {
            return Ok(set.clone());
        }
        let set: Hidden = Arc::new(aether_db::kids::hidden(pool, profile).await?);
        self.hidden
            .lock()
            .expect("kids cache")
            .insert(profile, (Instant::now(), set.clone()));
        Ok(set)
    }

    /// After an approval changed.
    pub fn forget(&self, profile: Uuid) {
        self.hidden.lock().expect("kids cache").remove(&profile);
        *self.kids.lock().expect("kids cache") = None;
    }
}

/// Set by the session extractor when the caller is a kids profile; read by [`layer`] on the
/// way out. The layer puts an empty one on every request, so no route needs to know.
#[derive(Clone, Default)]
pub struct KidsSlot(Arc<OnceLock<Uuid>>);

impl KidsSlot {
    pub fn mark(&self, profile: Uuid) {
        let _ = self.0.set(profile);
    }

    pub fn profile(&self) -> Option<Uuid> {
        self.0.get().copied()
    }
}

/// Every UUID written in `text` (bare or behind a prefix such as Subsonic's `al-`).
pub fn uuids_in(text: &str) -> impl Iterator<Item = Uuid> + '_ {
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(35)).filter_map(move |i| {
        let candidate = text.get(i..i + 36)?;
        (candidate.as_bytes()[8] == b'-')
            .then(|| Uuid::try_parse(candidate).ok())
            .flatten()
    })
}

/// Whether the path or query names a hidden id.
pub fn names_hidden(uri: &Uri, hidden: &HashSet<Uuid>) -> bool {
    uuids_in(uri.path())
        .chain(uri.query().into_iter().flat_map(uuids_in))
        .any(|id| hidden.contains(&id))
}

// Not `coverArt`: a visible playlist's cover may come from a hidden album.
const ID_KEYS: [&str; 7] = [
    "id",
    "trackId",
    "albumId",
    "artistId",
    "playlistId",
    "podcastId",
    "episodeId",
];

/// An entry a kids profile may not see: it names a hidden id or is marked explicit.
fn is_hidden(value: &Value, hidden: &HashSet<Uuid>) -> bool {
    let Value::Object(map) = value else {
        return false;
    };
    map.get("explicit") == Some(&Value::Bool(true))
        || ID_KEYS.iter().any(|key| {
            map.get(*key)
                .and_then(Value::as_str)
                .is_some_and(|text| uuids_in(text).any(|id| hidden.contains(&id)))
        })
}

/// Drops hidden entries from every list in `value`; whether any went.
pub fn filter(value: &mut Value, hidden: &HashSet<Uuid>) -> bool {
    match value {
        Value::Array(items) => {
            let before = items.len();
            items.retain(|item| !is_hidden(item, hidden));
            let mut changed = items.len() != before;
            for item in items.iter_mut() {
                changed |= filter(item, hidden);
            }
            changed
        }
        Value::Object(map) => map
            .values_mut()
            .fold(false, |changed, v| filter(v, hidden) | changed),
        _ => false,
    }
}

fn not_found() -> Response {
    ApiError::NotFound("Not found").into_response()
}

/// The `/api` layer: see the module docs.
pub async fn layer(State(state): State<AppState>, mut request: Request, next: Next) -> Response {
    let slot = KidsSlot::default();
    request.extensions_mut().insert(slot.clone());
    // A kids answer differs from the same URL's answer to a parent: never a 304 against a copy
    // the browser kept from the parent. The token says the profile without a database trip.
    let (parts, body) = request.into_parts();
    let token_profile = crate::auth::token_from_request(&parts)
        .and_then(|token| state.jwt.decode(&token).ok())
        .map(|claims| claims.profile().into_uuid());
    let mut request = Request::from_parts(parts, body);
    if let Some(profile) = token_profile
        && state.kids.is_kids(&state.pool, profile).await
    {
        for name in [
            header::IF_NONE_MATCH,
            header::IF_MODIFIED_SINCE,
            header::IF_RANGE,
        ] {
            request.headers_mut().remove(name);
        }
    }
    let uri = request.uri().clone();
    let response = next.run(request).await;
    let Some(profile) = slot.profile() else {
        return response;
    };
    let hidden = match state.kids.hidden(&state.pool, profile).await {
        Ok(hidden) => hidden,
        Err(error) => return ApiError::from(error).into_response(),
    };
    shape(response, &uri, &hidden).await
}

/// A kids profile's answer: 404 for a hidden id, hidden entries dropped from JSON lists.
pub async fn shape(response: Response, uri: &Uri, hidden: &HashSet<Uuid>) -> Response {
    if names_hidden(uri, hidden) {
        return not_found();
    }
    let is_json = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.starts_with("application/json"));
    if !is_json || !response.status().is_success() {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_FILTERED_BYTES).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let gzip = parts
        .headers
        .get(header::CONTENT_ENCODING)
        .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"gzip"));
    let text = if gzip {
        use std::io::Read;
        let mut out = Vec::new();
        if flate2::read::GzDecoder::new(&bytes[..])
            .read_to_end(&mut out)
            .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        out
    } else {
        bytes.to_vec()
    };
    let Ok(mut value) = serde_json::from_slice::<Value>(&text) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    if is_hidden(&value, hidden) {
        return not_found();
    }
    parts.headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    for name in [header::ETAG, header::LAST_MODIFIED] {
        parts.headers.remove(name);
    }
    if !filter(&mut value, hidden) {
        // Nothing hidden: the answer as written (key order and all).
        return Response::from_parts(parts, Body::from(bytes));
    }
    for name in [
        header::CONTENT_ENCODING,
        header::CONTENT_LENGTH,
        header::ETAG,
        header::LAST_MODIFIED,
    ] {
        parts.headers.remove(name);
    }
    parts.headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    Response::from_parts(
        parts,
        Body::from(serde_json::to_vec(&value).unwrap_or_default()),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn hidden_entries_leave_every_list() {
        let a = Uuid::now_v7();
        let b = Uuid::now_v7();
        let hidden = HashSet::from([a]);
        let mut v = json!({
            "tracks": [{"id": a.to_string()}, {"id": b.to_string()}],
            "albums": [{"id": b.to_string(), "songs": [{"albumId": a.to_string()}]}],
            "song": [{"id": format!("tr-{a}")}],
            "shows": [{"id": 12, "explicit": true}, {"id": 13, "explicit": false}],
            "ids": [a.to_string()],
        });
        assert!(filter(&mut v, &hidden));
        assert_eq!(v["tracks"], json!([{"id": b.to_string()}]));
        assert_eq!(v["albums"][0]["songs"], json!([]));
        assert_eq!(v["song"], json!([]));
        assert_eq!(v["shows"], json!([{"id": 13, "explicit": false}]));
        assert_eq!(
            v["ids"].as_array().unwrap().len(),
            1,
            "bare id lists are left alone"
        );
    }

    #[test]
    fn a_request_naming_a_hidden_id_is_found() {
        let a = Uuid::now_v7();
        let hidden = HashSet::from([a]);
        for uri in [
            format!("/api/library/tracks/{a}/stream"),
            format!("/rest/stream.view?id=al-{a}&u=x"),
        ] {
            assert!(names_hidden(&uri.parse().unwrap(), &hidden), "{uri}");
        }
        let other: Uri = format!("/api/library/albums/{}", Uuid::now_v7())
            .parse()
            .unwrap();
        assert!(!names_hidden(&other, &hidden));
    }
}
