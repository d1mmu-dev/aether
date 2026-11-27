//! The calls of the Home page's library rows (upstream `lib/api.ts` `getRecentlyListened`, `getRecentlyAdded`,
//! `getRecommendationsForYou`, `getRadioRow("home")`), each with upstream's `limit=10`.
//!
//! Paths and the reply shapes are pure and tested natively against the server's real replies; the async wrappers only
//! send them through [`ApiClient`].

use aether_api_types::library::Artist;
use aether_api_types::podcasts::DiscoveryItem;
use aether_api_types::radio::RadioRowReply;
use aether_api_types::recommendations::{ForYouReply, RecommendedArtist};
use serde::Deserialize;

use super::client::{ApiClient, ApiError};
use crate::pages::search::encode_query;

/// Upstream asks every Home row for ten entries.
pub const ROW_LIMIT: u32 = 10;

/// `GET /api/library/recently-listened?limit=10`: artists and podcasts, last played first.
pub fn recently_listened_path() -> String {
    format!("/api/library/recently-listened?limit={ROW_LIMIT}")
}

/// `GET /api/library/recently-added?limit=10`: the artists whose music arrived last.
pub fn recently_added_path() -> String {
    format!("/api/library/recently-added?limit={ROW_LIMIT}")
}

/// `GET /api/recommendations/for-you?limit=10`: artists like the ones this profile plays most.
pub fn for_you_path() -> String {
    format!("/api/recommendations/for-you?limit={ROW_LIMIT}")
}

/// `GET /api/podcasts/charts?limit=10&offset=0`: Apple's overall chart (upstream `getPodcastChart(null, 10)`, in its
/// `URLSearchParams` order; no `ai=`, so the profile's own AI-label setting applies).
pub fn popular_podcasts_path() -> String {
    format!("/api/podcasts/charts?limit={ROW_LIMIT}&offset=0")
}

/// `GET /api/library/radio/row?scope=home&tz=<zone>`: Home's own selection of stations (upstream
/// `useRadioRow("home")`), with their covers.
pub fn home_radio_row_path(tz: &str) -> String {
    format!("/api/library/radio/row?scope=home&tz={}", encode_query(tz))
}

/// The same row without covers (aether `covers=none`, D-290): the tiles first, their covers after.
pub fn home_radio_stations_path(tz: &str) -> String {
    format!("{}&covers=none", home_radio_row_path(tz))
}

/// One entry of the recently listened row, as the server sends both of its kinds (an artist row with `type:
/// "artist"`, or a podcast with its in-progress episode's `progress` and the show's `author`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenedItem {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cover_art: Option<String>,
    #[serde(rename = "type")]
    pub kind: String,
    /// Percent of the episode heard (podcasts only).
    #[serde(default)]
    pub progress: Option<f64>,
    #[serde(default)]
    pub author: Option<String>,
}

/// What an entry opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Listened {
    Artist,
    Podcast,
    /// A kind aether-web has no page for (upstream also lists audiobooks, M6b).
    Other,
}

impl ListenedItem {
    pub fn listened(&self) -> Listened {
        match self.kind.as_str() {
            "artist" => Listened::Artist,
            "podcast" => Listened::Podcast,
            _ => Listened::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ListenedReply {
    pub items: Vec<ListenedItem>,
}

/// `GET /library/recently-added`: library artist rows (plus an always-null `userHeroUrl`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AddedReply {
    pub artists: Vec<Artist>,
}

pub async fn recently_listened(client: &ApiClient) -> Result<Vec<ListenedItem>, ApiError> {
    client
        .get::<ListenedReply>(&recently_listened_path())
        .await
        .map(|r| r.items)
}

pub async fn recently_added(client: &ApiClient) -> Result<Vec<Artist>, ApiError> {
    client
        .get::<AddedReply>(&recently_added_path())
        .await
        .map(|r| r.artists)
}

pub async fn for_you(client: &ApiClient) -> Result<Vec<RecommendedArtist>, ApiError> {
    client
        .get::<ForYouReply>(&for_you_path())
        .await
        .map(|r| r.artists)
}

pub async fn popular_podcasts(client: &ApiClient) -> Result<Vec<DiscoveryItem>, ApiError> {
    let mut shows: Vec<DiscoveryItem> = client.get(&popular_podcasts_path()).await?;
    // Upstream `.slice(0, 10)`.
    shows.truncate(ROW_LIMIT as usize);
    Ok(shows)
}

pub async fn home_radio_stations(client: &ApiClient, tz: &str) -> Result<RadioRowReply, ApiError> {
    client.get(&home_radio_stations_path(tz)).await
}

pub async fn home_radio_row(client: &ApiClient, tz: &str) -> Result<RadioRowReply, ApiError> {
    client.get(&home_radio_row_path(tz)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn row_paths_ask_ten_like_upstream() {
        assert_eq!(
            recently_listened_path(),
            "/api/library/recently-listened?limit=10"
        );
        assert_eq!(
            recently_added_path(),
            "/api/library/recently-added?limit=10"
        );
        assert_eq!(for_you_path(), "/api/recommendations/for-you?limit=10");
        assert_eq!(
            popular_podcasts_path(),
            "/api/podcasts/charts?limit=10&offset=0"
        );
        assert_eq!(
            home_radio_row_path("Europe/Warsaw"),
            "/api/library/radio/row?scope=home&tz=Europe%2FWarsaw"
        );
        assert_eq!(
            home_radio_stations_path(""),
            "/api/library/radio/row?scope=home&tz=&covers=none"
        );
    }

    #[test]
    fn recently_listened_decodes_the_servers_artists_and_podcasts() {
        let reply: ListenedReply = serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/podcasts_recently_listened_response.json"
        ))
        .unwrap();
        let [podcast, artist] = &reply.items[..] else {
            panic!("two items expected: {reply:?}");
        };
        assert_eq!(podcast.listened(), Listened::Podcast);
        assert_eq!(podcast.name, "Race Show");
        assert_eq!(podcast.author.as_deref(), Some("Race Author"));
        assert_eq!(podcast.progress, Some(10.0));
        assert_eq!(
            podcast.cover_art.as_deref(),
            Some("http://127.0.0.1:46427/img/race.png")
        );
        assert_eq!(artist.listened(), Listened::Artist);
        assert_eq!(artist.id, "01a1d732-5e21-7190-aca2-dcc705aaf906");
        assert_eq!(artist.cover_art, None);
        assert_eq!(artist.progress, None);
        let audiobook: ListenedItem =
            serde_json::from_value(json!({"id": "b", "name": "Book", "type": "audiobook"}))
                .unwrap();
        assert_eq!(audiobook.listened(), Listened::Other);
    }

    #[test]
    fn recently_added_decodes_artist_rows_with_the_extra_hero_field() {
        // `artist_json` plus `userHeroUrl`, as `routes/library/artists.rs` `recently_added` sends it.
        let reply: AddedReply = serde_json::from_value(json!({"artists": [{
            "id": "01a2027e-9d94-7611-a1fb-04a304a39867", "mbid": null, "name": "Faraway Band",
            "heroUrl": "01a2027e-9d94-7611-a1fb-04a304a39867", "coverArt": "01a2027e-9d94-7611-a1fb-04a304a39867",
            "albumCount": 2, "trackCount": 9, "userHeroUrl": null
        }]}))
        .unwrap();
        assert_eq!(reply.artists.len(), 1);
        assert_eq!(reply.artists[0].name, "Faraway Band");
        assert_eq!(reply.artists[0].album_count, 2);
    }

    #[test]
    fn popular_podcasts_decode_the_servers_chart() {
        let shows: Vec<DiscoveryItem> = serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/podcasts_charts_response.json"
        ))
        .unwrap();
        assert!(!shows.is_empty());
        assert!(shows.iter().all(|s| !s.title.is_empty()));
    }

    #[test]
    fn for_you_decodes_library_and_name_only_artists() {
        let reply: ForYouReply = serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/m5b_recommendations_response.json"
        ))
        .unwrap();
        assert_eq!(reply.artists.len(), 2);
        assert_eq!(reply.artists[1].id, "Nowhere Collective");
        assert_eq!(reply.artists[1].cover_art, None);
    }
}
