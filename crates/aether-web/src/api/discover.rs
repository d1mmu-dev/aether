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

/// The discover search for one kind: `music` (artists), `albums` or `songs`.
fn kind_path(kind: &str, q: &str) -> String {
    format!("/api/search/discover?type={kind}&limit=10&q={}", encode(q))
}

/// The results of `kind` whose `type` is `item` (other kinds are left out).
async fn search<T: serde::de::DeserializeOwned>(
    client: &ApiClient,
    kind: &str,
    item: &str,
    q: &str,
) -> Result<Vec<T>, ApiError> {
    let found: Found = client.get(&kind_path(kind, q)).await?;
    Ok(found
        .results
        .into_iter()
        .filter(|v| v["type"] == item)
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

pub async fn search_artists(client: &ApiClient, q: &str) -> Result<Vec<ArtistHit>, ApiError> {
    search(client, "music", "music", q).await
}

/// One MusicBrainz album of the search (D-410).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumHit {
    pub rg_mbid: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// The library album of this release group.
    #[serde(default)]
    pub library_album_id: Option<String>,
}

pub async fn search_albums(client: &ApiClient, q: &str) -> Result<Vec<AlbumHit>, ApiError> {
    search(client, "albums", "album", q).await
}

/// One MusicBrainz song of the search, on the album it is shown with (D-410).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SongHit {
    pub recording_mbid: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    pub rg_mbid: String,
    #[serde(default)]
    pub year: Option<i32>,
    #[serde(default)]
    pub cover_url: Option<String>,
    /// A library track of this recording.
    #[serde(default)]
    pub library_track_id: Option<String>,
}

pub async fn search_songs(client: &ApiClient, q: &str) -> Result<Vec<SongHit>, ApiError> {
    search(client, "songs", "song", q).await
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
            kind_path("music", "Złote bloki & co"),
            "/api/search/discover?type=music&limit=10&q=Z%C5%82ote%20bloki%20%26%20co"
        );
    }

    #[test]
    fn album_and_song_hits_decode() {
        let a: AlbumHit = serde_json::from_value(serde_json::json!({
            "type": "album", "rgMbid": "r", "title": "Alpenpässe", "artist": "Minenwerfer",
            "kind": "Album", "year": 2019, "coverUrl": null, "libraryAlbumId": null
        }))
        .unwrap();
        assert_eq!((a.title.as_str(), a.year), ("Alpenpässe", Some(2019)));
        let s: SongHit = serde_json::from_value(serde_json::json!({
            "type": "song", "recordingMbid": "c", "title": "Get Lucky", "artist": "Daft Punk",
            "album": "Random Access Memories", "rgMbid": "r", "year": 2013, "durationSecs": 369,
            "coverUrl": "https://coverartarchive.org/x", "libraryTrackId": "t"
        }))
        .unwrap();
        assert_eq!(s.album, "Random Access Memories");
        assert_eq!(s.library_track_id.as_deref(), Some("t"));
        assert_eq!(
            kind_path("songs", "a b"),
            "/api/search/discover?type=songs&limit=10&q=a%20b"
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
