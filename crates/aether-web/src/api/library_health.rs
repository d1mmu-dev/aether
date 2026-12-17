//! Library health (D-417): `GET /api/library/health` (the numbers), `GET /api/library/health/{issue}`
//! (the albums or missing songs behind one) and `POST /api/library/health/covers/{album}` (queue the
//! album's artist for enrichment, which fills missing covers). Admin only on the server; the page also
//! checks. Lyrics are fetched song by song through the existing lyrics route (LRCLIB on demand).

use serde::Deserialize;

use super::client::{ApiClient, ApiError};

/// Items per page.
pub const PAGE: i64 = 20;

/// The issues with a list, in the order the page shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    NoCover,
    NoLyrics,
    NoMbid,
    Missing,
}

impl Issue {
    pub const ALL: [Issue; 4] = [
        Issue::NoCover,
        Issue::NoLyrics,
        Issue::NoMbid,
        Issue::Missing,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Issue::NoCover => "noCover",
            Issue::NoLyrics => "noLyrics",
            Issue::NoMbid => "noMbid",
            Issue::Missing => "missing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issues {
    pub no_cover: i64,
    pub no_lyrics: i64,
    pub no_mbid: i64,
    pub missing: i64,
    pub unreadable: i64,
}

impl Issues {
    pub fn count(&self, issue: Issue) -> i64 {
        match issue {
            Issue::NoCover => self.no_cover,
            Issue::NoLyrics => self.no_lyrics,
            Issue::NoMbid => self.no_mbid,
            Issue::Missing => self.missing,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub albums: i64,
    pub tracks: i64,
    pub tracks_with_lyrics: i64,
    pub issues: Issues,
}

/// An album with the issue, or a missing song (`track_id`, `track`, `path`) with its album.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub album_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub tracks: i64,
    #[serde(default)]
    pub with_lyrics: i64,
    #[serde(default)]
    pub without_lyrics: Vec<String>,
    #[serde(default)]
    pub track_id: Option<String>,
    #[serde(default)]
    pub track: Option<String>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Page {
    pub total: i64,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Queued {
    pub queued: bool,
}

pub fn page_path(issue: Issue, offset: i64) -> String {
    format!(
        "/api/library/health/{}?offset={offset}&limit={PAGE}",
        issue.id()
    )
}

pub fn cover_path(album: &str) -> String {
    format!("/api/library/health/covers/{album}")
}

pub fn lyrics_path(track: &str) -> String {
    format!("/api/library/tracks/{track}/lyrics")
}

pub async fn counts(client: &ApiClient) -> Result<Counts, ApiError> {
    client.get("/api/library/health").await
}

pub async fn page(client: &ApiClient, issue: Issue, offset: i64) -> Result<Page, ApiError> {
    client.get(&page_path(issue, offset)).await
}

pub async fn queue_cover(client: &ApiClient, album: &str) -> Result<Queued, ApiError> {
    client.post_empty(&cover_path(album)).await
}

/// Asks for each song's lyrics in turn (stored, else LRCLIB); `progress(done)` after each one. Stops
/// at the first failed request.
pub async fn fetch_lyrics(
    client: &ApiClient,
    tracks: &[String],
    progress: impl Fn(usize),
) -> Result<(), ApiError> {
    for (n, t) in tracks.iter().enumerate() {
        client.get::<serde_json::Value>(&lyrics_path(t)).await?;
        progress(n + 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_name_the_issue_and_the_page() {
        assert_eq!(
            page_path(Issue::NoLyrics, 40),
            "/api/library/health/noLyrics?offset=40&limit=20"
        );
        assert_eq!(cover_path("a1"), "/api/library/health/covers/a1");
        assert_eq!(lyrics_path("t1"), "/api/library/tracks/t1/lyrics");
        let ids: Vec<&str> = Issue::ALL.iter().map(|i| i.id()).collect();
        assert_eq!(ids, ["noCover", "noLyrics", "noMbid", "missing"]);
    }

    #[test]
    fn counts_and_pages_decode() {
        let c: Counts = serde_json::from_str(
            r#"{"albums":3,"tracks":7,"tracksWithLyrics":3,
            "issues":{"noCover":1,"noLyrics":2,"noMbid":1,"missing":1,"unreadable":1}}"#,
        )
        .unwrap();
        assert_eq!(c.issues.count(Issue::NoLyrics), 2);
        assert_eq!(c.issues.unreadable, 1);
        let p: Page = serde_json::from_str(
            r#"{"issue":"noLyrics","total":1,"offset":0,"limit":20,"items":[{"albumId":"a1",
            "title":"Blood Fire Death","artist":"Bathory","year":1988,"tracks":3,"withLyrics":1,
            "withoutLyrics":["t2","t3"]}]}"#,
        )
        .unwrap();
        assert_eq!(p.items[0].without_lyrics, ["t2", "t3"]);
        let m: Page = serde_json::from_str(
            r#"{"issue":"missing","total":1,"offset":0,"limit":20,"items":[{"albumId":"a1",
            "title":"Hammerheart","artist":"Bathory","year":null,"trackId":"t9","track":"Song 3",
            "path":"Bathory/Hammerheart/03.flac"}]}"#,
        )
        .unwrap();
        assert_eq!(
            m.items[0].path.as_deref(),
            Some("Bathory/Hammerheart/03.flac")
        );
        assert_eq!(m.items[0].tracks, 0);
    }
}
