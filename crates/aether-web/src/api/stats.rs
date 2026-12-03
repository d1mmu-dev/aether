//! Read-only listening statistics. Uses the existing profile-scoped server contract.
use super::client::{ApiClient, ApiError};
use crate::i18n::Msg;
use crate::pages::search::encode_query;
pub use aether_api_types::stats::StatsResponse;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Period {
    #[default]
    Days30,
    Months12,
    All,
}
impl Period {
    pub const ALL: [Self; 3] = [Self::Days30, Self::Months12, Self::All];

    pub fn label(self) -> Msg {
        match self {
            Self::Days30 => Msg::StatsDays30,
            Self::Months12 => Msg::StatsMonths12,
            Self::All => Msg::StatsAllTime,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Days30 => "30d",
            Self::Months12 => "12mo",
            Self::All => "all",
        }
    }

    pub fn path(self, zone: &str) -> String {
        let period = self.key();
        format!("/api/stats?period={period}&tz={}", encode_query(zone))
    }
}

pub async fn read(
    client: &ApiClient,
    period: Period,
    zone: &str,
) -> Result<StatsResponse, ApiError> {
    client.get(&period.path(zone)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn periods_use_the_existing_server_contract_and_encode_timezone() {
        assert_eq!(Period::Days30.path("UTC"), "/api/stats?period=30d&tz=UTC");
        assert_eq!(
            Period::Months12.path("Europe/Warsaw"),
            "/api/stats?period=12mo&tz=Europe%2FWarsaw"
        );
        assert_eq!(
            Period::All.path("UTC&other=1"),
            "/api/stats?period=all&tz=UTC%26other%3D1"
        );
    }

    #[test]
    fn canonical_stats_fixture_decodes_without_inventing_analysis_values() {
        let response: StatsResponse = serde_json::from_str(include_str!(
            "../../../aether-api-types/tests/fixtures/stats_response_s1_response.json"
        ))
        .unwrap();
        assert_eq!(response.listening.plays, 3);
        assert!(!response.listening.top_tracks.is_empty());
        assert!(response.listening.shape.is_empty());
        assert!(
            response
                .listening
                .drift
                .iter()
                .all(|month| month.energy.is_none())
        );
    }
}
