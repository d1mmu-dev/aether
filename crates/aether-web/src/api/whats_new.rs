//! `GET /api/whats-new/changelog`: every release, newest first, with what the server knows about each item for
//! this profile (`aether-api::routes::whats_new::changelog`). The reply is the shared
//! `aether_api_types::releases::ChangelogReply`.

use aether_api_types::releases::ChangelogReply;

use super::client::{ApiClient, ApiError};

pub const CHANGELOG_PATH: &str = "/api/whats-new/changelog";

pub async fn changelog(client: &ApiClient) -> Result<ChangelogReply, ApiError> {
    client.get(CHANGELOG_PATH).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::api::codec::{decode, value_to_js};

    /// aether's production answer: its own catalog is empty (D-267).
    pub(crate) const EMPTY: &str = include_str!(
        "../../../aether-api-types/tests/fixtures/m5b_whats_new_changelog_response.json"
    );
    /// A captured answer with one release, a note item and an explicitly answered choice.
    pub(crate) const ONE_RELEASE: &str = include_str!(
        "../../../aether-api-types/tests/fixtures/m5b_heads_whats_new_changelog_response.json"
    );

    pub(crate) fn through(fixture: &str) -> ChangelogReply {
        decode(value_to_js(serde_json::from_str(fixture).unwrap())).unwrap()
    }

    #[test]
    fn the_path_is_the_servers_changelog_route() {
        assert_eq!(CHANGELOG_PATH, "/api/whats-new/changelog");
    }

    #[test]
    fn the_empty_production_answer_decodes() {
        let reply = through(EMPTY);
        assert!(reply.releases.is_empty());
        assert_eq!(reply.open_count, 0);
    }

    #[test]
    fn a_captured_release_decodes_with_its_items_and_answer() {
        let reply = through(ONE_RELEASE);
        assert_eq!(reply.releases.len(), 1);
        let r = &reply.releases[0];
        assert_eq!(
            (r.version.as_str(), r.title.as_str(), r.date.as_str()),
            ("0.2.0", "Kima 0.2.0", "2026-11-01")
        );
        assert!(!r.dismissed);
        assert_eq!(r.items.len(), 2);
        assert_eq!(r.items[0].kind, "note");
        assert_eq!(r.items[0].answer, None);
        let answer = r.items[1].answer.as_ref().unwrap();
        assert!(answer.enabled);
        assert_eq!(answer.decided_by, "EXPLICIT");
        assert_eq!(
            r.items[1].discloses.as_deref(),
            Some("Nothing leaves this machine.")
        );
    }
}
