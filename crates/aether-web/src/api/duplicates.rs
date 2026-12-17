//! Duplicate songs and albums (D-416): `GET /api/library/duplicates?kind=tracks|albums` (admin only on
//! the server; the page also checks). Deleting a copy uses the library delete routes with its files
//! (`crate::library_delete`, D-382): a song, a whole album, or the songs of one folder of an album.

use serde::Deserialize;

use super::client::{ApiClient, ApiError};
use crate::library_delete::Kind;

/// Groups per page.
pub const PAGE: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Tracks,
    Albums,
}

impl Tab {
    pub fn kind(self) -> &'static str {
        match self {
            Tab::Tracks => "tracks",
            Tab::Albums => "albums",
        }
    }
}

pub fn page_path(tab: Tab, offset: i64) -> String {
    format!(
        "/api/library/duplicates?kind={}&offset={offset}&limit={PAGE}",
        tab.kind()
    )
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AlbumRef {
    pub id: String,
    pub title: String,
}

/// One copy: a song (`album` set) or an album copy (`folder`, `trackIds` set).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<AlbumRef>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub codec: Option<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub whole_album: bool,
    #[serde(default)]
    pub track_ids: Vec<String>,
    #[serde(default)]
    pub tracks: Option<i64>,
    #[serde(default)]
    pub codecs: Vec<String>,
    pub lossless: bool,
    #[serde(default)]
    pub bitrate: Option<i64>,
    pub duration: i64,
    pub plays: i64,
}

impl Member {
    /// What deleting this copy sends, in order: the song, the whole album, or each song of its folder.
    pub fn deletes(&self) -> Vec<(Kind, String)> {
        match (&self.album_id, self.whole_album) {
            (None, _) => vec![(Kind::Track, self.id.clone())],
            (Some(album), true) => vec![(Kind::Album, album.clone())],
            (Some(_), false) => self
                .track_ids
                .iter()
                .map(|t| (Kind::Track, t.clone()))
                .collect(),
        }
    }

    /// Where the copy lives: the song's file or the album copy's folder.
    pub fn place(&self) -> String {
        self.path
            .clone()
            .or_else(|| self.folder.clone())
            .unwrap_or_default()
    }

    /// The format chips: codec(s), lossless or not, and the bit rate.
    pub fn formats(&self) -> String {
        let codecs = match &self.codec {
            Some(c) => c.to_uppercase(),
            None => self.codecs.join("/").to_uppercase(),
        };
        match self.bitrate {
            Some(b) if b > 0 => format!("{codecs} · {b} kb/s"),
            _ => codecs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    #[serde(rename = "match")]
    pub matched: String,
    pub suggested_keep: Option<String>,
    pub members: Vec<Member>,
}

impl Group {
    /// Every copy but the suggested one.
    pub fn others(&self) -> Vec<&Member> {
        self.members
            .iter()
            .filter(|m| Some(&m.id) != self.suggested_keep.as_ref())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Page {
    pub total: i64,
    pub offset: i64,
    pub groups: Vec<Group>,
}

pub async fn page(client: &ApiClient, tab: Tab, offset: i64) -> Result<Page, ApiError> {
    client.get(&page_path(tab, offset)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    const TRACKS: &str = r#"{"kind":"tracks","total":1,"offset":0,"limit":20,"groups":[{"match":"recording",
        "suggestedKeep":"t1","members":[
        {"id":"t1","title":"A","artist":"X","album":{"id":"a1","title":"Al"},"path":"X/Al/1.flac","codec":"flac",
         "lossless":true,"bitrate":900,"duration":200,"plays":3,"addedAt":"2026-12-17T10:00:00Z"},
        {"id":"t2","title":"A","artist":"X","album":{"id":"a2","title":"Al 2"},"path":"X/Al 2/1.mp3","codec":"mp3",
         "lossless":false,"bitrate":320,"duration":201,"plays":0,"addedAt":null}]}]}"#;

    const ALBUMS: &str = r#"{"kind":"albums","total":2,"offset":0,"limit":20,"groups":[{"match":"name",
        "suggestedKeep":"a1","members":[
        {"id":"a1","albumId":"a1","title":"Al","artist":"X","year":1988,"folder":"X/Al","wholeAlbum":true,
         "trackIds":["t1","t2"],"tracks":2,"codecs":["flac"],"lossless":true,"bitrate":900,"duration":400,"plays":1,"addedAt":null},
        {"id":"t3","albumId":"a2","title":"Al","artist":"X","year":null,"folder":"X/Al [MP3]","wholeAlbum":false,
         "trackIds":["t3","t4"],"tracks":2,"codecs":["aac","mp3"],"lossless":false,"bitrate":null,"duration":400,"plays":0,"addedAt":null}]}]}"#;

    #[test]
    fn paths_name_the_tab_and_the_page() {
        assert_eq!(
            page_path(Tab::Albums, 40),
            "/api/library/duplicates?kind=albums&offset=40&limit=20"
        );
        assert_eq!(
            page_path(Tab::Tracks, 0),
            "/api/library/duplicates?kind=tracks&offset=0&limit=20"
        );
    }

    #[test]
    fn a_song_page_decodes_and_deletes_by_song() {
        let page: Page = serde_json::from_str(TRACKS).unwrap();
        let g = &page.groups[0];
        assert_eq!(g.matched, "recording");
        let others = g.others();
        assert_eq!(others.len(), 1);
        assert_eq!(others[0].id, "t2");
        assert_eq!(others[0].deletes(), [(Kind::Track, "t2".to_owned())]);
        assert_eq!(others[0].place(), "X/Al 2/1.mp3");
        assert_eq!(others[0].formats(), "MP3 · 320 kb/s");
    }

    #[test]
    fn an_album_copy_deletes_the_album_or_its_folder_songs() {
        let page: Page = serde_json::from_str(ALBUMS).unwrap();
        let g = &page.groups[0];
        assert_eq!(g.members[0].deletes(), [(Kind::Album, "a1".to_owned())]);
        let part = &g.others()[0];
        assert_eq!(
            part.deletes(),
            [
                (Kind::Track, "t3".to_owned()),
                (Kind::Track, "t4".to_owned())
            ]
        );
        assert_eq!(part.place(), "X/Al [MP3]");
        assert_eq!(part.formats(), "AAC/MP3");
    }
}
