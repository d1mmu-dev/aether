//! Artists outside the library (D-403): `GET /api/search/discover?type=music` and
//! `GET /api/discover/artists/{mbid}`; albums outside the library (D-406):
//! `GET /api/discover/albums/{rgMbid}`.

use serde::Deserialize;

use super::client::{ApiClient, ApiError};

/// One MusicBrainz artist of the search.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistHit {
    pub mbid: String,
    pub name: String,
    #[serde(default)]
    pub disambiguation: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    /// The library artist with this MBID.
    #[serde(default)]
    pub library_id: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    #[serde(default)]
    results: Vec<serde_json::Value>,
}

/// Percent-encodes a query value.
fn encode(q: &str) -> String {
    q.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn search_path(q: &str) -> String {
    format!("/api/search/discover?type=music&limit=10&q={}", encode(q))
}

/// The artists among the discover results (other kinds are left out).
pub async fn search_artists(client: &ApiClient, q: &str) -> Result<Vec<ArtistHit>, ApiError> {
    let found: Found = client.get(&search_path(q)).await?;
    Ok(found
        .results
        .into_iter()
        .filter(|v| v["type"] == "music")
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// One album or EP of an artist page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistAlbum {
    pub rg_mbid: String,
    pub title: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// The library album that holds it.
    #[serde(default)]
    pub library_album_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Artist {
    pub mbid: String,
    pub name: String,
    #[serde(default)]
    pub disambiguation: Option<String>,
    #[serde(default)]
    pub country: Option<String>,
    #[serde(default)]
    pub library_id: Option<String>,
    #[serde(default)]
    pub albums: Vec<ArtistAlbum>,
}

pub fn artist_path(mbid: &str) -> String {
    format!("/api/discover/artists/{mbid}")
}

pub async fn artist(client: &ApiClient, mbid: &str) -> Result<Artist, ApiError> {
    client.get(&artist_path(mbid)).await
}

/// The lead artist of an album page.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumArtist {
    pub mbid: String,
    pub name: String,
    /// The library artist with this MBID.
    #[serde(default)]
    pub library_id: Option<String>,
}

/// One MusicBrainz album with its tracklist.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Album {
    pub rg_mbid: String,
    pub title: String,
    #[serde(rename = "type", default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// Every credited name, "A, B".
    #[serde(default)]
    pub credit: String,
    #[serde(default)]
    pub artist: Option<AlbumArtist>,
    /// The library album that holds it.
    #[serde(default)]
    pub library_album_id: Option<String>,
    /// By disc and number; none when MusicBrainz lists no songs.
    #[serde(default)]
    pub tracks: Vec<crate::api::library::MissingTrack>,
}

pub fn album_path(mbid: &str) -> String {
    format!("/api/discover/albums/{mbid}")
}

pub async fn album(client: &ApiClient, mbid: &str) -> Result<Album, ApiError> {
    client.get(&album_path(mbid)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_search_path_encodes_the_query() {
        assert_eq!(
            search_path("Złote bloki & co"),
            "/api/search/discover?type=music&limit=10&q=Z%C5%82ote%20bloki%20%26%20co"
        );
    }

    #[test]
    fn an_artist_page_decodes() {
        let a: Artist = serde_json::from_value(serde_json::json!({
            "mbid": "m", "name": "Mrozu", "disambiguation": null, "country": "PL", "kind": "Person",
            "libraryId": null, "albums": [{"rgMbid": "r", "title": "Aura", "type": "EP", "year": 2016,
            "coverUrl": "https://coverartarchive.org/x", "libraryAlbumId": "a"}]
        }))
        .unwrap();
        assert_eq!(a.albums[0].library_album_id.as_deref(), Some("a"));
        assert_eq!(a.albums[0].kind, "EP");
    }

    #[test]
    fn an_album_page_decodes() {
        let a: Album = serde_json::from_value(serde_json::json!({
            "rgMbid": "r", "title": "Złote bloki", "type": "Album", "year": 2019, "coverUrl": null,
            "credit": "Mrozu", "artist": {"mbid": "m", "name": "Mrozu", "libraryId": null},
            "libraryAlbumId": null,
            "tracks": [{"discNumber": 1, "trackNumber": 2, "title": "Nic", "durationSecs": null}]
        }))
        .unwrap();
        assert_eq!(a.artist.unwrap().name, "Mrozu");
        assert_eq!((a.tracks[0].disc, a.tracks[0].number), (1, 2));
    }
}
