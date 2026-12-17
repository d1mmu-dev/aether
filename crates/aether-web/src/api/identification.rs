//! Metadata identification (D-315 review, D-415 actions): the stored autotag state of albums and the
//! actions on them — a MusicBrainz search (one album or every unmatched one), apply (tags written into
//! the files), skip and undo of the newest run. The routes are admin-only on the server; the page also
//! checks before asking.
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use super::client::{ApiClient, ApiError};
use crate::pages::search::encode_query;

/// Albums per list page.
pub const PAGE_SIZE: i64 = 50;

/// Review states the server stores (`autotag_albums.state`; no row reads as `new`).
pub const STATES: [&str; 9] = [
    "new",
    "queued",
    "searching",
    "proposed",
    "no_candidates",
    "failed",
    "applying",
    "applied",
    "skipped",
];

/// Recommendation levels of a scored proposal.
pub const RECOMMENDATIONS: [&str; 3] = ["strong", "medium", "none"];

/// What the list shows: the submitted search text and filters, and the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListQuery {
    pub q: String,
    pub state: Option<&'static str>,
    pub recommendation: Option<&'static str>,
    pub offset: i64,
}

/// `GET /api/library/autotag/albums`: fixed page size, filters only when set, the search text trimmed
/// and omitted when blank.
pub fn albums_path(query: &ListQuery) -> String {
    let mut path = format!(
        "/api/library/autotag/albums?limit={PAGE_SIZE}&offset={}",
        query.offset.max(0)
    );
    if let Some(state) = query.state {
        path.push_str(&format!("&state={}", encode_query(state)));
    }
    if let Some(level) = query.recommendation {
        path.push_str(&format!("&recommendation={}", encode_query(level)));
    }
    let q = query.q.trim();
    if !q.is_empty() {
        path.push_str(&format!("&q={}", encode_query(q)));
    }
    path
}

/// `GET /api/library/autotag/albums/{id}`, optionally showing one stored candidate instead of the
/// server's chosen/best one. Both values are encoded as one path segment / query value.
pub fn album_path(album: &str, candidate: Option<&str>) -> String {
    let mut path = format!("/api/library/autotag/albums/{}", encode_query(album));
    if let Some(candidate) = candidate {
        path.push_str(&format!("?candidateId={}", encode_query(candidate)));
    }
    path
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumList {
    pub albums: Vec<AlbumRow>,
    pub total: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumRow {
    pub album_id: String,
    pub artist: String,
    pub album: String,
    pub year: Option<i32>,
    pub track_count: i64,
    pub state: String,
    pub recommendation: Option<String>,
    pub distance: Option<f64>,
    pub issues: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    pub album: LocalAlbum,
    pub state: String,
    pub recommendation: Option<String>,
    pub error: Option<String>,
    pub candidates: Vec<Candidate>,
    pub conflict: Option<Conflict>,
    pub selected: Option<Selected>,
    pub user_mbid_kept: bool,
    /// The album's newest apply run (the one Undo acts on).
    #[serde(default)]
    pub last_run: Option<LastRun>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastRun {
    pub id: String,
    /// `queued`, `writing`, `organizing`, `done`, `failed`, `undoing`, `undone`, `undo_failed`.
    pub state: String,
    #[serde(default)]
    pub error: Option<String>,
}

/// What the server can do now (`GET /api/library/autotag/capabilities`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub identify_enabled: bool,
    pub files: Availability,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Availability {
    pub available: bool,
    /// The server's reason when not available, shown as received.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Queued {
    pub queued: i64,
}

/// Whether the server is still working on the album: a search waiting or running, or its newest run
/// not finished. The page polls the album while this holds.
pub fn is_working(detail: &AlbumDetail) -> bool {
    matches!(detail.state.as_str(), "queued" | "searching" | "applying")
        || detail.last_run.as_ref().is_some_and(|r| {
            matches!(
                r.state.as_str(),
                "queued" | "writing" | "organizing" | "undoing"
            )
        })
}

/// Whether the server accepts an undo of this run (`request_undo`: a finished run).
pub fn undoable(run: &LastRun) -> bool {
    matches!(run.state.as_str(), "done" | "failed" | "undo_failed")
}

/// `POST /api/library/autotag/search`: one album, or every album without a release match.
pub fn search_body(album: Option<&str>) -> Value {
    match album {
        Some(id) => json!({ "albumIds": [id] }),
        None => json!({ "all": true }),
    }
}

/// The apply always writes the tags into the files (owner decision, D-415).
pub fn apply_body(candidate: &str) -> Value {
    json!({ "candidateId": candidate, "target": "files" })
}

/// `apply` or `skip` of one album.
pub fn album_action_path(album: &str, action: &str) -> String {
    format!(
        "/api/library/autotag/albums/{}/{action}",
        encode_query(album)
    )
}

pub fn undo_path(run: &str) -> String {
    format!("/api/library/autotag/runs/{}/undo", encode_query(run))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalAlbum {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub year: Option<i32>,
    pub tracks: Vec<LocalTrack>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTrack {
    pub id: String,
    pub path: String,
    pub disc: i32,
    pub track_no: i32,
    pub title: String,
    pub artist: String,
    /// Seconds.
    pub duration: i64,
    pub recording_mbid: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Candidate {
    pub id: String,
    pub release_mbid: String,
    pub title: String,
    pub artist: String,
    pub date: Option<String>,
    pub country: Option<String>,
    /// Medium formats; MusicBrainz may not know one.
    pub media: Vec<Option<String>>,
    pub label: Option<String>,
    pub catalog_number: Option<String>,
    pub barcode: Option<String>,
    pub track_count: u64,
    pub distance: f64,
    pub recommendation: String,
    pub penalties: BTreeMap<String, f64>,
    pub origin: String,
    /// Fetched more than 30 days ago.
    pub stale: bool,
}

/// Another album the proposal would merge into (same artist and title after applying).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub album_id: String,
    pub artist: String,
    pub title: String,
    pub year: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Selected {
    pub candidate_id: String,
    pub changes: Vec<Change>,
    pub mapping: Vec<Mapped>,
    pub missing: Vec<MissingTrack>,
    /// Local track ids without a release track.
    pub extra: Vec<String>,
}

/// Every field an apply would set; unchanged ones carry `proposed == current`. Values are heterogeneous
/// (text, numbers, flags, lists, `null` for what the database does not hold).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub track_id: Option<String>,
    pub field: String,
    pub current: Value,
    pub proposed: Value,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Mapped {
    pub track_id: String,
    pub local: MappedLocal,
    pub release: MappedRelease,
    pub distance: f64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedLocal {
    pub disc: i32,
    pub track_no: i32,
    pub title: String,
    /// Seconds.
    pub duration: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MappedRelease {
    pub medium: u32,
    pub position: u32,
    pub title: String,
    /// Milliseconds.
    pub length: Option<u64>,
}

/// A release track no local track maps to.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingTrack {
    pub medium: u32,
    pub position: u32,
    pub title: String,
    /// Milliseconds.
    pub length: Option<u64>,
}

pub async fn albums(client: &ApiClient, query: &ListQuery) -> Result<AlbumList, ApiError> {
    client.get(&albums_path(query)).await
}

pub async fn capabilities(client: &ApiClient) -> Result<Capabilities, ApiError> {
    client.get("/api/library/autotag/capabilities").await
}

pub async fn search(client: &ApiClient, album: Option<&str>) -> Result<Queued, ApiError> {
    client
        .post("/api/library/autotag/search", &search_body(album))
        .await
}

pub async fn apply(client: &ApiClient, album: &str, candidate: &str) -> Result<Value, ApiError> {
    client
        .post(&album_action_path(album, "apply"), &apply_body(candidate))
        .await
}

pub async fn skip(client: &ApiClient, album: &str) -> Result<Value, ApiError> {
    client.post_empty(&album_action_path(album, "skip")).await
}

pub async fn undo(client: &ApiClient, run: &str) -> Result<Value, ApiError> {
    client.post_empty(&undo_path(run)).await
}

pub async fn album(
    client: &ApiClient,
    album: &str,
    candidate: Option<&str>,
) -> Result<AlbumDetail, ApiError> {
    client.get(&album_path(album, candidate)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_path_has_a_fixed_page_size_and_only_the_set_filters() {
        assert_eq!(
            albums_path(&ListQuery::default()),
            "/api/library/autotag/albums?limit=50&offset=0"
        );
        let query = ListQuery {
            q: "  Café & co  ".into(),
            state: Some("no_candidates"),
            recommendation: Some("strong"),
            offset: 100,
        };
        assert_eq!(
            albums_path(&query),
            "/api/library/autotag/albums?limit=50&offset=100&state=no_candidates&recommendation=strong&q=Caf%C3%A9%20%26%20co"
        );
        let blank = ListQuery {
            q: " \t ".into(),
            offset: -5,
            ..ListQuery::default()
        };
        assert_eq!(
            albums_path(&blank),
            "/api/library/autotag/albums?limit=50&offset=0"
        );
    }

    #[test]
    fn detail_path_encodes_album_and_optional_candidate() {
        assert_eq!(
            album_path("01a2-ff", None),
            "/api/library/autotag/albums/01a2-ff"
        );
        assert_eq!(
            album_path("01a2-ff", Some("0b00-01")),
            "/api/library/autotag/albums/01a2-ff?candidateId=0b00-01"
        );
        assert_eq!(
            album_path("../x", Some("a&b")),
            "/api/library/autotag/albums/..%2Fx?candidateId=a%26b"
        );
    }

    #[test]
    fn action_paths_and_bodies() {
        assert_eq!(search_body(Some("a1")), json!({"albumIds": ["a1"]}));
        assert_eq!(search_body(None), json!({"all": true}));
        assert_eq!(
            apply_body("c1"),
            json!({"candidateId": "c1", "target": "files"})
        );
        assert_eq!(
            album_action_path("../x", "skip"),
            "/api/library/autotag/albums/..%2Fx/skip"
        );
        assert_eq!(undo_path("r1"), "/api/library/autotag/runs/r1/undo");
    }

    #[test]
    fn working_and_undoable_follow_the_album_and_its_newest_run() {
        let mut detail: AlbumDetail = serde_json::from_str(include_str!(
            "../../tests/fixtures/identification_album_new_response.json"
        ))
        .unwrap();
        assert!(detail.last_run.is_none() && !is_working(&detail));
        for state in ["queued", "searching", "applying"] {
            detail.state = state.into();
            assert!(is_working(&detail), "{state}");
        }
        detail.state = "applied".into();
        let run = |state: &str| -> LastRun {
            serde_json::from_value(json!({"id": "r", "state": state, "target": "files",
                "albumId": "a", "reorganize": false, "error": null}))
            .unwrap()
        };
        for state in ["queued", "writing", "organizing", "undoing"] {
            detail.last_run = Some(run(state));
            assert!(is_working(&detail), "{state}");
            assert!(!undoable(&run(state)), "{state}");
        }
        for state in ["done", "failed", "undo_failed"] {
            detail.last_run = Some(run(state));
            assert!(!is_working(&detail), "{state}");
            assert!(undoable(&run(state)), "{state}");
        }
        assert!(!undoable(&run("undone")));
        let caps: Capabilities = serde_json::from_value(json!({"identifyEnabled": true,
            "files": {"available": false, "reason": "read-only"},
            "copy": {"available": false, "reason": "x", "copyRunId": null}, "db": {"available": true}}))
        .unwrap();
        assert!(!caps.files.available && caps.files.reason.as_deref() == Some("read-only"));
    }

    #[test]
    fn list_fixture_decodes_states_issues_and_absent_proposals() {
        let list: AlbumList = serde_json::from_str(include_str!(
            "../../tests/fixtures/identification_albums_response.json"
        ))
        .unwrap();
        assert_eq!(list.total, 67);
        assert_eq!(list.albums.len(), 4);
        let first = &list.albums[0];
        assert_eq!(first.state, "new");
        assert_eq!(first.issues, ["folderSplit"]);
        assert!(first.recommendation.is_none() && first.distance.is_none());
        assert!(list.albums[1].year.is_none());
        assert_eq!(list.albums[2].issues, ["conflictingYears"]);
        let proposed = &list.albums[3];
        assert_eq!(proposed.recommendation.as_deref(), Some("medium"));
        assert_eq!(proposed.distance, Some(0.0812));
    }

    #[test]
    fn new_album_fixture_has_tracks_and_no_stored_proposal() {
        let detail: AlbumDetail = serde_json::from_str(include_str!(
            "../../tests/fixtures/identification_album_new_response.json"
        ))
        .unwrap();
        assert_eq!(detail.state, "new");
        assert_eq!(detail.album.tracks.len(), 2);
        assert_eq!(detail.album.tracks[1].track_no, 3);
        assert!(detail.candidates.is_empty());
        assert!(detail.selected.is_none() && detail.conflict.is_none());
        assert!(!detail.user_mbid_kept);
    }

    #[test]
    fn proposed_fixture_decodes_candidates_selection_and_flags() {
        let detail: AlbumDetail = serde_json::from_str(include_str!(
            "../../tests/fixtures/identification_album_proposed_response.json"
        ))
        .unwrap();
        assert_eq!(detail.candidates.len(), 2);
        let best = &detail.candidates[0];
        assert!(best.stale);
        assert_eq!(best.media, [Some("CD".to_owned()), None]);
        assert_eq!(best.penalties["year"], 0.0312);
        let selected = detail.selected.as_ref().unwrap();
        assert_eq!(selected.candidate_id, best.id);
        assert_eq!(selected.changes[2].proposed, serde_json::json!(2003));
        assert!(selected.changes[0].track_id.is_none());
        assert_eq!(selected.mapping[0].release.length, Some(181_000));
        assert_eq!(selected.missing[1].length, None);
        assert_eq!(selected.extra, [detail.album.tracks[1].id.clone()]);
        assert!(detail.conflict.as_ref().unwrap().year.is_none());
        assert!(detail.user_mbid_kept);
    }

    /// The parent's real GET payloads stay private (library names and paths); run explicitly with
    /// `AETHER_IDENTIFICATION_FIXTURES=<dir> cargo test -p aether-web --lib real_payloads -- --ignored`.
    #[test]
    #[ignore = "needs the private live payloads"]
    fn real_payloads_decode() {
        let dir = std::env::var("AETHER_IDENTIFICATION_FIXTURES")
            .expect("AETHER_IDENTIFICATION_FIXTURES must name the private fixture directory");
        let read = |name: &str| std::fs::read_to_string(format!("{dir}/{name}")).unwrap();
        let list: AlbumList = serde_json::from_str(&read("live-albums.json")).unwrap();
        assert_eq!(list.albums.len() as i64, PAGE_SIZE.min(list.total));
        let detail: AlbumDetail = serde_json::from_str(&read("live-album-detail.json")).unwrap();
        assert!(!detail.album.tracks.is_empty());
        assert!(detail.candidates.is_empty() && detail.selected.is_none());
        println!(
            "real list: total {} rows {}; real detail: state {} tracks {} candidates {}",
            list.total,
            list.albums.len(),
            detail.state,
            detail.album.tracks.len(),
            detail.candidates.len()
        );
    }
}
