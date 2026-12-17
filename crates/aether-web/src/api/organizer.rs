//! The library organizer (D-414): the folder pattern (saved in `/api/system-settings`), its live
//! examples, and the runs under `/api/library/organizer/*` (preview, per-album rows, apply, undo).
//! Every route is admin-only on the server; the page also checks before asking.

use serde::Deserialize;
use serde_json::{Value, json};

use super::client::{ApiClient, ApiError};
use crate::pages::search::encode_query;

/// Albums per page of a run's preview.
pub const ALBUMS_PAGE: i64 = 20;

/// The variables a folder pattern can use, in the order the help lists them.
pub const VARIABLES: [&str; 9] = [
    "albumartist",
    "artist",
    "album",
    "year",
    "title",
    "track",
    "disc",
    "disctotal",
    "tracktotal",
];

/// States in which a run is still being worked on by the server.
pub fn is_working(state: &str) -> bool {
    matches!(state, "planning" | "applying" | "undoing")
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Patterns {
    pub organizer_path_template: String,
    pub organizer_compilation_template: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Example {
    pub compilation: bool,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Examples {
    pub examples: Vec<Example>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Capabilities {
    pub copy_available: bool,
    pub move_available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Summary {
    pub tracks: i64,
    pub planned: i64,
    pub sidecars: i64,
    pub unchanged: i64,
    pub collisions: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: String,
    pub mode: String,
    pub state: String,
    pub created_at: Option<String>,
    #[serde(default)]
    pub summary: Option<Summary>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub switched_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Runs {
    pub runs: Vec<Run>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: i64,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub case_only: bool,
    pub state: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub collision: bool,
    #[serde(default)]
    pub track_id: Option<String>,
}

impl Row {
    /// A row that moves nothing (already in place).
    pub fn unchanged(&self) -> bool {
        self.state == "unchanged" || self.from == self.to
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumGroup {
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub album: Option<String>,
    pub rows: Vec<Row>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AlbumPage {
    pub albums: Vec<AlbumGroup>,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Started {
    pub run_id: String,
}

/// The body of `POST /api/library/organizer/template-preview`.
pub fn template_body(album: &str, compilation: &str) -> Value {
    json!({ "template": album, "compilationTemplate": compilation })
}

/// The settings save: blank fields go back to the server's default.
pub fn save_body(album: &str, compilation: &str) -> Value {
    json!({
        "organizerPathTemplate": album.trim(),
        "organizerCompilationTemplate": compilation.trim(),
    })
}

pub fn albums_path(run: &str, offset: i64) -> String {
    format!(
        "/api/library/organizer/runs/{}/albums?limit={ALBUMS_PAGE}&offset={}",
        encode_query(run),
        offset.max(0)
    )
}

pub fn run_path(run: &str, action: Option<&str>) -> String {
    let base = format!("/api/library/organizer/runs/{}", encode_query(run));
    match action {
        Some(a) => format!("{base}/{a}"),
        None => format!("{base}?limit=1"),
    }
}

/// Whether the run got as far as applying: done, or failed after its preview (a failed preview has
/// no summary).
fn applied(r: &Run) -> bool {
    r.state == "done" || (r.state == "failed" && r.summary.is_some())
}

/// The newest applied user run, if it can be undone now (not undone already, never switched to).
/// The autotagger undoes its own reorganize runs.
pub fn undoable(runs: &[Run]) -> Option<&Run> {
    runs.iter()
        .filter(|r| r.origin.as_deref() != Some("autotag"))
        .find(|r| applied(r) || matches!(r.state.as_str(), "undone" | "applying" | "undoing"))
        .filter(|r| applied(r) && r.switched_at.is_none())
}

/// `2026-12-17T09:54:12Z` shown as `2026-12-17 10:54` at `offset` seconds east of UTC (the
/// browser's). Anything unparsable is shown as received.
pub fn local_minute(rfc3339: &str, offset: i32) -> String {
    let num = |range: std::ops::Range<usize>| rfc3339.get(range)?.parse::<i64>().ok();
    let parsed = (|| {
        Some((
            num(0..4)?,
            num(5..7)?,
            num(8..10)?,
            num(11..13)?,
            num(14..16)?,
        ))
    })();
    let Some((y, m, d, hh, mm)) = parsed.filter(|_| rfc3339.ends_with('Z')) else {
        return rfc3339.to_owned();
    };
    // Howard Hinnant's days-from-civil and civil-from-days.
    let (y0, mp) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y0.div_euclid(400);
    let yoe = y0 - era * 400;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let minutes = days * 1440 + hh * 60 + mm + i64::from(offset) / 60;
    let (days, minute) = (minutes.div_euclid(1440), minutes.rem_euclid(1440));
    let era = days.div_euclid(146_097);
    let doe = days - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", minute / 60, minute % 60)
}

pub async fn patterns(client: &ApiClient) -> Result<Patterns, ApiError> {
    client.get("/api/system-settings").await
}

pub async fn save(client: &ApiClient, album: &str, compilation: &str) -> Result<Value, ApiError> {
    client
        .post("/api/system-settings", &save_body(album, compilation))
        .await
}

pub async fn examples(
    client: &ApiClient,
    album: &str,
    compilation: &str,
) -> Result<Examples, ApiError> {
    client
        .post(
            "/api/library/organizer/template-preview",
            &template_body(album, compilation),
        )
        .await
}

pub async fn capabilities(client: &ApiClient) -> Result<Capabilities, ApiError> {
    client.get("/api/library/organizer/capabilities").await
}

pub async fn runs(client: &ApiClient) -> Result<Runs, ApiError> {
    client.get("/api/library/organizer/runs").await
}

pub async fn run(client: &ApiClient, id: &str) -> Result<Run, ApiError> {
    client.get(&run_path(id, None)).await
}

pub async fn albums(client: &ApiClient, id: &str, offset: i64) -> Result<AlbumPage, ApiError> {
    client.get(&albums_path(id, offset)).await
}

/// The preview body: the whole library, or only `albums` (the identification page's "organize this
/// album").
pub fn preview_body(mode: &str, albums: Option<&[&str]>) -> Value {
    match albums {
        Some(ids) => json!({ "mode": mode, "albumIds": ids }),
        None => json!({ "mode": mode }),
    }
}

pub async fn preview(
    client: &ApiClient,
    mode: &str,
    albums: Option<&[&str]>,
) -> Result<Started, ApiError> {
    client
        .post(
            "/api/library/organizer/preview",
            &preview_body(mode, albums),
        )
        .await
}

/// The run the page opens on: one the server is still working on, else the newest run when it is a
/// preview waiting to be applied (e.g. one just started for a single album).
pub fn followed(runs: &[Run]) -> Option<&Run> {
    runs.iter()
        .find(|r| is_working(&r.state))
        .or_else(|| runs.first().filter(|r| r.state == "previewed"))
}

/// `apply` or `undo`.
pub async fn act(client: &ApiClient, id: &str, action: &str) -> Result<Started, ApiError> {
    client.post_empty(&run_path(id, Some(action))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(state: &str) -> Run {
        Run {
            id: state.into(),
            mode: "move".into(),
            state: state.into(),
            created_at: None,
            summary: None,
            error: None,
            origin: None,
            switched_at: None,
        }
    }

    #[test]
    fn paths_and_bodies() {
        assert_eq!(
            albums_path("0192f0d6-0000", 40),
            "/api/library/organizer/runs/0192f0d6-0000/albums?limit=20&offset=40"
        );
        assert_eq!(
            run_path("a/b", Some("apply")),
            "/api/library/organizer/runs/a%2Fb/apply"
        );
        assert_eq!(run_path("x", None), "/api/library/organizer/runs/x?limit=1");
        assert_eq!(
            save_body(" $album/$title ", ""),
            json!({"organizerPathTemplate": "$album/$title", "organizerCompilationTemplate": ""})
        );
        assert_eq!(
            template_body("a", "b"),
            json!({"template": "a", "compilationTemplate": "b"})
        );
        assert_eq!(preview_body("move", None), json!({"mode": "move"}));
        assert_eq!(
            preview_body("move", Some(&["a1"])),
            json!({"mode": "move", "albumIds": ["a1"]})
        );
    }

    #[test]
    fn the_page_follows_a_working_run_or_the_newest_preview() {
        assert!(followed(&[]).is_none());
        let runs = [run("previewed"), run("done")];
        assert_eq!(followed(&runs).map(|r| r.state.as_str()), Some("previewed"));
        let runs = [run("done"), run("previewed")];
        assert!(followed(&runs).is_none());
        let runs = [run("done"), run("planning")];
        assert_eq!(followed(&runs).map(|r| r.state.as_str()), Some("planning"));
    }

    #[test]
    fn only_the_newest_applied_run_can_be_undone() {
        let runs = [run("previewed"), run("done"), run("done")];
        assert_eq!(undoable(&runs).map(|r| r.state.as_str()), Some("done"));
        assert!(std::ptr::eq(undoable(&runs).unwrap(), &runs[1]));
        // An undone newer run hides the older one.
        assert!(undoable(&[run("undone"), run("done")]).is_none());
        let mut switched = run("done");
        switched.switched_at = Some("2026-12-17T10:00:00Z".into());
        assert!(undoable(&[switched]).is_none());
        assert!(undoable(&[run("planning"), run("superseded")]).is_none());
        // A failed preview never applied anything; a failed apply did.
        assert!(undoable(&[run("failed")]).is_none());
        let mut part = run("failed");
        part.summary = Some(Summary::default());
        assert!(undoable(&[part]).is_some());
        let mut autotag = run("done");
        autotag.origin = Some("autotag".into());
        assert!(undoable(&[autotag.clone()]).is_none());
        assert!(undoable(&[autotag, run("done")]).is_some());
    }

    #[test]
    fn times_are_shown_in_local_time() {
        assert_eq!(
            local_minute("2026-12-17T09:54:12.5Z", 3600),
            "2026-12-17 10:54"
        );
        assert_eq!(
            local_minute("2026-12-31T23:30:00Z", 3600),
            "2027-01-01 00:30"
        );
        assert_eq!(
            local_minute("2024-03-01T00:10:00Z", -3600),
            "2024-02-29 23:10"
        );
        assert_eq!(local_minute("2026-06-01T12:00:00Z", 0), "2026-06-01 12:00");
        assert_eq!(local_minute("garbage", 3600), "garbage");
    }

    #[test]
    fn decodes_a_run_page() {
        let page: AlbumPage = serde_json::from_value(json!({
            "albums": [{"albumId": "a", "artist": "Bathory", "album": "Hammerheart", "rows": [
                {"id": 1, "trackId": "t", "from": "x/1.flac", "to": "Bathory/Hammerheart (1990)/01 Shores.flac",
                 "caseOnly": false, "state": "planned", "note": null, "collision": true,
                 "albumId": "a", "album": "Hammerheart", "artist": "Bathory", "guessed": []},
                {"id": 2, "trackId": null, "from": "y", "to": "y", "caseOnly": false,
                 "state": "unchanged", "note": null, "collision": false}
            ]}],
            "total": 1
        }))
        .unwrap();
        assert!(page.albums[0].rows[0].collision && !page.albums[0].rows[0].unchanged());
        assert!(page.albums[0].rows[1].unchanged());
        let r: Run = serde_json::from_value(json!({
            "id": "r", "mode": "move", "state": "previewed", "sourceRoot": "/m", "targetRoot": "/m",
            "createdAt": "2026-12-17T10:00:00Z", "finishedAt": null, "switchedAt": null,
            "summary": {"tracks": 4, "planned": 5, "sidecars": 1, "unchanged": 0, "collisions": 0},
            "error": null, "albumIds": null, "origin": "user", "lastAction": "apply", "rows": [], "total": 5
        }))
        .unwrap();
        assert_eq!(r.summary.unwrap().planned, 5);
        assert!(is_working("applying") && !is_working("previewed"));
    }
}
