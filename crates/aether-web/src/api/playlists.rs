//! Playlist writes of the album page: `POST /api/playlists/{id}/items/batch` adds many tracks in one request.
//! The server takes 1 to 500 ids, skips the ones the playlist already holds (`skippedExisting`) and counts
//! unknown or missing ones (`skippedInvalid`); its `items` echo is not read here.

use aether_api_types::library::Track;
use serde::{Deserialize, Serialize};

use crate::api::client::{ApiClient, ApiError};

/// The request body: track ids in the order they should be appended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddBatch {
    pub track_ids: Vec<String>,
}

/// What the server did with the batch.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddBatchAnswer {
    pub added: i64,
    pub skipped_existing: i64,
    pub skipped_invalid: i64,
}

pub fn batch_path(playlist_id: &str) -> String {
    format!("/api/playlists/{playlist_id}/items/batch")
}

/// Every track of an album, in the album's own (disc, track) order.
pub fn album_batch(tracks: &[Track]) -> AddBatch {
    AddBatch {
        track_ids: tracks.iter().map(|t| t.id.to_string()).collect(),
    }
}

pub async fn add_batch(
    client: &ApiClient,
    playlist_id: &str,
    body: &AddBatch,
) -> Result<AddBatchAnswer, ApiError> {
    client.post(&batch_path(playlist_id), body).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::library::tests::album_fixture;

    #[test]
    fn an_album_goes_in_one_batch_in_album_order() {
        let album = album_fixture();
        let ids: Vec<String> = album.tracks.iter().map(|t| t.id.to_string()).collect();
        assert!(ids.len() > 1);
        assert_eq!(
            album_batch(&album.tracks),
            AddBatch {
                track_ids: ids.clone()
            }
        );
        assert_eq!(
            serde_json::to_value(album_batch(&album.tracks)).unwrap(),
            serde_json::json!({ "trackIds": ids })
        );
    }

    #[test]
    fn the_batch_goes_to_the_playlist_and_its_answer_is_read() {
        let id = "0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
        assert_eq!(batch_path(id), format!("/api/playlists/{id}/items/batch"));
        let answer: AddBatchAnswer = serde_json::from_str(include_str!(
            "../../tests/fixtures/playlist_add_batch_response.json"
        ))
        .unwrap();
        assert_eq!(
            answer,
            AddBatchAnswer {
                added: 2,
                skipped_existing: 1,
                skipped_invalid: 1
            }
        );
    }
}
