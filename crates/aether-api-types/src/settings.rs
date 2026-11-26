//! `GET /api/settings`: the signed-in user's own settings. The M9 Settings page only shows the
//! account slice (`auth::MeResponse`, `auth::ChangePassword`); this shape is the rest of that endpoint.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserSettings {
    pub user_id: Uuid,
    /// Owner profile on M-PROF servers (D-242); `userId` remains the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_id: Option<Uuid>,
    /// `original`, `high`, `medium` or `low`.
    pub playback_quality: String,
    pub wifi_only: bool,
    pub offline_enabled: bool,
    pub max_cache_size_mb: i32,
    pub share_live_listening: bool,
    /// Always `false` in aether.
    pub has_listenbrainz_token: bool,
    /// Always `false` in aether.
    pub live_sharing_available: bool,
    /// aether-only (D-207): `hide` (default) or `show` AI-labelled podcasts and episodes.
    #[serde(default = "hide")]
    pub podcast_ai_content: String,
    /// aether-only (D-287): the profile's interface language id, `None` when not chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_locale: Option<String>,
    /// aether-only (D-287): the profile's interface theme id, `None` when not chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ui_theme: Option<String>,
    /// aether-only (D-319): the profile's own podcast chart country, `None` when not chosen. Left out when
    /// `None`, so a serialized DTO never posts `null` (which clears the choice); the server's own GET answer
    /// is built separately and still says `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podcast_chart_country: Option<String>,
    /// aether-only (D-319): the server-wide chart country that applies without a choice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub podcast_chart_country_default: Option<String>,
}

/// Interface language ids a profile may store (`uiLocale`); the web catalogue tests check its `Locale` ids
/// against this list, the API validates with it and migration 0066 constrains the column to it.
pub const UI_LOCALES: [&str; 2] = ["en", "pl"];
/// Interface theme ids a profile may store (`uiTheme`), in selector order; see [`UI_LOCALES`].
pub const UI_THEMES: [&str; 4] = ["midnight-slate", "abyss", "graphite", "daylight"];

/// `POST /api/settings` body for the interface preferences; absent fields are left alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearancePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_locale: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ui_theme: Option<String>,
}

fn hide() -> String {
    "hide".into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> serde_json::Value {
        json!({
            "userId": "00000000-0000-0000-0000-000000000001", "playbackQuality": "original",
            "wifiOnly": false, "offlineEnabled": false, "maxCacheSizeMb": 1, "shareLiveListening": true,
            "hasListenbrainzToken": false, "liveSharingAvailable": false
        })
    }

    #[test]
    fn chart_country_choice_and_default_decode() {
        let mut v = base();
        v["podcastChartCountry"] = json!("pl");
        v["podcastChartCountryDefault"] = json!("de");
        let s: UserSettings = serde_json::from_value(v).unwrap();
        assert_eq!(s.podcast_chart_country.as_deref(), Some("pl"));
        assert_eq!(s.podcast_chart_country_default.as_deref(), Some("de"));
        let mut v = base();
        v["podcastChartCountry"] = serde_json::Value::Null;
        let s: UserSettings = serde_json::from_value(v).unwrap();
        assert_eq!(s.podcast_chart_country, None);
        assert_eq!(s.podcast_chart_country_default, None);
    }

    #[test]
    fn an_unchosen_chart_country_is_not_serialized_as_null() {
        // A serialized DTO must never carry `"podcastChartCountry": null`: posted back, the server
        // reads that as "clear the profile's choice".
        let s: UserSettings = serde_json::from_value(base()).unwrap();
        let out = serde_json::to_value(&s).unwrap();
        assert!(out.get("podcastChartCountry").is_none(), "{out}");
        let mut v = base();
        v["podcastChartCountry"] = json!("pl");
        let out = serde_json::to_value(serde_json::from_value::<UserSettings>(v).unwrap()).unwrap();
        assert_eq!(out["podcastChartCountry"], "pl");
    }
}
