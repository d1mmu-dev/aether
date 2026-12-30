//! `GET /api/library/albums/{id}` and `GET /api/library/artists/{id}`: one album with its tracks, one artist with
//! its albums (each with all its tracks).
//!
//! No shared detail DTO exists in `aether-api-types`; the handlers (`aether-api::routes::library::{albums,
//! artists}`) build these answers from exactly the list objects (`library::Album`, `Artist`, `Track`) plus a few
//! keys. These types flatten the shared list types and add only the keys this frontend reads; every other key
//! (genres, tags, similarArtists, ...) is ignored.

use aether_api_types::library::{Album, Artist, Track};
use serde::Deserialize;

use super::client::{ApiClient, ApiError};

/// `GET /api/library/albums/{id}`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AlbumDetail {
    #[serde(flatten)]
    pub album: Album,
    /// Ordered by disc, track number, title (server side).
    pub tracks: Vec<Track>,
}

impl AlbumDetail {
    /// The album's tracks the library lacks (`missingTracks`, upstream's key; D-402), by disc
    /// and number; entries that do not read as one are left out.
    pub fn missing_tracks(&self) -> Vec<MissingTrack> {
        self.album
            .missing_tracks
            .iter()
            .filter_map(|v| serde_json::from_value(v.clone()).ok())
            .collect()
    }
}

/// One entry of `missingTracks`: upstream's `title`/`trackNumber` plus the disc and length.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingTrack {
    #[serde(default = "first_disc", rename = "discNumber")]
    pub disc: i32,
    #[serde(default, rename = "trackNumber")]
    pub number: i32,
    pub title: String,
    #[serde(default)]
    pub duration_secs: Option<i32>,
}

fn first_disc() -> i32 {
    1
}

/// `GET /api/library/artists/{id}`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    #[serde(flatten)]
    pub artist: Artist,
    /// Ordered by year (oldest first, year-less last), title (server side); each carries all its tracks.
    pub albums: Vec<AlbumDetail>,
    /// The person's text, else the stored (Wikipedia extract) one: plain text, `null` when none.
    #[serde(default)]
    pub bio: Option<String>,
    /// A MetadataEditor override of the name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// Shown genres (the person's, else the stored ones).
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub has_user_overrides: bool,
    /// Upstream "Fans also like": the stored similar artists, library ones resolved (server order, by match).
    #[serde(default)]
    pub similar_artists: Vec<SimilarArtist>,
    /// The artist's MusicBrainz albums and EPs the library lacks (D-399), newest first; absent
    /// on other servers.
    #[serde(default)]
    pub available_albums: Vec<AvailableAlbum>,
}

/// One entry of `availableAlbums`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailableAlbum {
    pub rg_mbid: String,
    pub title: String,
    /// `Album` or `EP`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub year: Option<i32>,
    /// A Cover Art Archive URL the server proxies.
    #[serde(default)]
    pub cover_url: Option<String>,
}

/// One entry of `similarArtists` (server `ResolvedSimilar`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimilarArtist {
    /// The library artist's id, else the name.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(default)]
    pub owned_album_count: i64,
    #[serde(default)]
    pub weight: Option<f64>,
    #[serde(default)]
    pub in_library: bool,
}

pub fn album_path(id: &str) -> String {
    format!("/api/library/albums/{id}")
}

pub fn artist_path(id: &str) -> String {
    format!("/api/library/artists/{id}")
}

pub async fn album(client: &ApiClient, id: &str) -> Result<AlbumDetail, ApiError> {
    client.get(&album_path(id)).await
}

pub async fn artist(client: &ApiClient, id: &str) -> Result<ArtistDetail, ApiError> {
    client.get(&artist_path(id)).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::api::codec::{decode, value_to_js};
    use serde::de::DeserializeOwned;

    const ID: &str = "01a1aad3-f0c5-7497-b4eb-7e286abae363";

    fn through<T: DeserializeOwned>(fixture: &str) -> T {
        decode(value_to_js(serde_json::from_str(fixture).unwrap())).unwrap()
    }

    pub(crate) fn album_fixture() -> AlbumDetail {
        through(include_str!(
            "../../tests/fixtures/library_album_detail_response.json"
        ))
    }

    pub(crate) fn artist_fixture() -> ArtistDetail {
        through(include_str!(
            "../../tests/fixtures/library_artist_detail_response.json"
        ))
    }

    #[test]
    fn missing_tracks_read_upstream_and_aether_entries() {
        assert!(album_fixture().missing_tracks().is_empty());
        let mut v: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/library_album_detail_response.json"
        ))
        .unwrap();
        v["missingTracks"] = serde_json::json!([
            {"title": "Gone", "trackNumber": 2, "discNumber": 2, "durationSecs": 200, "previewUrl": null},
            {"title": "Upstream", "trackNumber": 5, "previewUrl": null},
            {"trackNumber": 6},
        ]);
        let detail: AlbumDetail = decode(value_to_js(v)).unwrap();
        assert_eq!(
            detail.missing_tracks(),
            [
                MissingTrack {
                    disc: 2,
                    number: 2,
                    title: "Gone".into(),
                    duration_secs: Some(200)
                },
                MissingTrack {
                    disc: 1,
                    number: 5,
                    title: "Upstream".into(),
                    duration_secs: None
                },
            ]
        );
    }

    #[test]
    fn available_albums_decode_and_default_to_none() {
        assert!(artist_fixture().available_albums.is_empty());
        let mut v: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/library_artist_detail_response.json"
        ))
        .unwrap();
        v["availableAlbums"] = serde_json::json!([{"rgMbid": ID, "title": "Missing",
            "type": "EP", "year": null, "coverUrl": "https://coverartarchive.org/x"}]);
        let detail: ArtistDetail = decode(value_to_js(v)).unwrap();
        assert_eq!(
            detail.available_albums,
            [AvailableAlbum {
                rg_mbid: ID.into(),
                title: "Missing".into(),
                kind: "EP".into(),
                year: None,
                cover_url: Some("https://coverartarchive.org/x".into()),
            }]
        );
    }

    #[test]
    fn paths_name_one_album_or_artist() {
        assert_eq!(album_path(ID), format!("/api/library/albums/{ID}"));
        assert_eq!(artist_path(ID), format!("/api/library/artists/{ID}"));
    }

    #[test]
    fn the_album_answer_decodes_with_its_tracks() {
        let detail = album_fixture();
        assert_eq!(detail.album.id.to_string(), ID);
        assert_eq!(detail.album.title, "Double Album");
        assert_eq!(detail.album.year, Some(2004));
        assert_eq!(detail.album.artist.name, "Disc Band");
        assert_eq!(detail.album.track_count, 6);
        assert_eq!(detail.album.duration, 120);
        assert_eq!(detail.tracks.len(), 6);
        assert_eq!(detail.tracks[3].disc_number, Some(2));
        assert_eq!(detail.tracks[3].title, "Song 2-1");
        assert_eq!(detail.tracks[0].codec.as_deref(), Some("mp3"));
    }

    #[test]
    fn the_artist_answer_decodes_with_albums_and_their_tracks() {
        let detail = artist_fixture();
        assert_eq!(detail.artist.name, "Disc Band");
        assert_eq!(detail.artist.album_count, 1);
        assert_eq!(detail.artist.cover_art, None);
        assert_eq!(detail.bio, None);
        assert_eq!(detail.display_name, None);
        assert_eq!(detail.albums.len(), 1);
        assert_eq!(detail.albums[0].album.title, "Double Album");
        assert_eq!(detail.albums[0].tracks.len(), 6);
    }

    #[test]
    fn an_artist_bio_image_and_display_name_are_read_when_present() {
        let mut v: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/library_artist_detail_response.json"
        ))
        .unwrap();
        let id = v["id"].clone();
        v["coverArt"] = id.clone();
        v["image"] = id;
        v["bio"] = "First line.\n\nSecond <b>line</b>.".into();
        v["displayName"] = "The Disc Band".into();
        let detail: ArtistDetail = decode(value_to_js(v)).unwrap();
        assert_eq!(
            detail.artist.cover_art.as_deref(),
            Some(detail.artist.id.to_string().as_str())
        );
        assert_eq!(
            detail.bio.as_deref(),
            Some("First line.\n\nSecond <b>line</b>.")
        );
        assert_eq!(detail.display_name.as_deref(), Some("The Disc Band"));
    }

    #[test]
    fn an_artist_answer_without_albums_is_a_shape_error() {
        let mut v: serde_json::Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/library_artist_detail_response.json"
        ))
        .unwrap();
        v.as_object_mut().unwrap().remove("albums");
        let err = decode::<ArtistDetail>(value_to_js(v)).unwrap_err();
        assert!(err.contains("albums"), "{err}");
    }
}
