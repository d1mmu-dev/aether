//! Audio quality labels: the source file in track lists, the served stream in the player (D316).
//!
//! Bit rates are kb/s exactly as stored (the scanner keeps lofty's `audio_bitrate`) and as
//! `stream-info` reports them; they describe data rate, not how good a file sounds. A file's
//! bit rate is the average from its metadata (for VBR, not the instantaneous rate).

use aether_api_types::library::StreamInfo;

use crate::i18n::{self, Locale, Msg};
use crate::player::{episode_ids, stream_url};

/// The quality names `/stream?quality=` accepts.
const QUALITIES: [&str; 4] = ["original", "high", "medium", "low"];

/// `FLAC · 1087 kbps` (`kb/s` in Polish); one part alone when the other is unknown, a
/// translated "unknown" when both are. Blank formats and non-positive bit rates are unknown.
pub fn label(locale: Locale, format: Option<&str>, kbps: Option<i32>) -> String {
    let format = format
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(str::to_uppercase);
    let rate = kbps
        .and_then(|k| u64::try_from(k).ok())
        .filter(|&k| k > 0)
        .map(|k| i18n::bitrate(locale, k));
    match (format, rate) {
        (Some(f), Some(r)) => format!("{f} · {r}"),
        (Some(f), None) => f,
        (None, Some(r)) => r,
        (None, None) => Msg::QualityUnknown.text(locale).to_owned(),
    }
}

/// Tooltip of a track list's quality badge: it is the source file's quality.
pub fn source_hint(locale: Locale) -> String {
    Msg::QualitySourceHint.text(locale).to_owned()
}

/// Label of what the player streams.
pub fn stream_label(locale: Locale, info: &StreamInfo) -> String {
    label(locale, info.format.as_deref(), info.bitrate_kbps)
}

/// Tooltip of the player's label: original file, or transcoded from the source.
pub fn stream_hint(locale: Locale, info: &StreamInfo) -> String {
    if !info.transcoded {
        return Msg::QualityOriginalHint.text(locale).to_owned();
    }
    let source = label(
        locale,
        info.source_format.as_deref(),
        info.source_bitrate_kbps,
    );
    i18n::quality_transcoded_hint(locale, &stream_label(locale, info), &source)
}

/// Where the player's quality lookup stands for the current `<audio>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// Nothing to show (podcast episodes: their stream quality is not known).
    Hidden,
    Loading,
    Known(StreamInfo),
    /// The lookup failed: playback continues on the profile-default URL, quality unknown.
    Unknown,
}

/// The quality of one `<audio>` generation. A result for another generation is ignored, so a
/// late answer can never label the next track or a signed-out player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NowQuality {
    generation: u64,
    item: Option<String>,
    lookup: Lookup,
}

impl Default for NowQuality {
    fn default() -> Self {
        NowQuality {
            generation: 0,
            item: None,
            lookup: Lookup::Hidden,
        }
    }
}

impl NowQuality {
    /// A new `<audio>` for `item`: loading for library tracks, hidden for episodes.
    pub fn begin(generation: u64, item: &str) -> Self {
        let lookup = if info_path(item).is_some() {
            Lookup::Loading
        } else {
            Lookup::Hidden
        };
        NowQuality {
            generation,
            item: Some(item.to_owned()),
            lookup,
        }
    }

    /// Records the lookup outcome when it belongs to this generation's pending lookup.
    pub fn resolve(&mut self, generation: u64, lookup: Lookup) -> bool {
        if self.item.is_none() || generation != self.generation || self.lookup != Lookup::Loading {
            return false;
        }
        self.lookup = lookup;
        true
    }

    /// What to show while `current` is the queue's current item id.
    pub fn shown_for(&self, current: Option<&str>) -> Lookup {
        match current {
            Some(id) if self.item.as_deref() == Some(id) => self.lookup.clone(),
            _ => Lookup::Hidden,
        }
    }
}

/// `stream-info` path for a library queue entry; `None` for an episode.
pub fn info_path(item_id: &str) -> Option<String> {
    episode_ids(item_id)
        .is_none()
        .then(|| format!("/api/library/tracks/{item_id}/stream-info"))
}

/// The `<audio>` URL for a library entry: pinned to the resolved quality so the label names the
/// bytes; without a usable answer, the profile-default URL (playback still works, label unknown).
pub fn audio_source(item_id: &str, token: &str, info: Option<StreamInfo>) -> (String, Lookup) {
    match info {
        Some(info) if QUALITIES.contains(&info.quality.as_str()) => (
            format!(
                "/api/library/tracks/{item_id}/stream?quality={}&token={token}",
                info.quality
            ),
            Lookup::Known(info),
        ),
        _ => (stream_url(item_id, token), Lookup::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(quality: &str, format: &str, kbps: i32, source: Option<(&str, i32)>) -> StreamInfo {
        StreamInfo {
            quality: quality.into(),
            transcoded: quality != "original",
            format: Some(format.into()),
            bitrate_kbps: Some(kbps),
            source_format: source.map(|s| s.0.into()),
            source_bitrate_kbps: source.map(|s| s.1),
        }
    }

    #[test]
    fn label_names_format_and_bitrate_per_locale() {
        assert_eq!(
            label(Locale::En, Some("flac"), Some(1087)),
            "FLAC · 1087 kbps"
        );
        assert_eq!(
            label(Locale::Pl, Some("flac"), Some(1087)),
            "FLAC · 1087 kb/s"
        );
        assert_eq!(label(Locale::En, Some("mp3"), Some(320)), "MP3 · 320 kbps");
    }

    #[test]
    fn label_never_shows_a_non_positive_or_missing_part() {
        for kbps in [None, Some(0), Some(-1)] {
            assert_eq!(label(Locale::En, Some("flac"), kbps), "FLAC");
            assert_eq!(label(Locale::En, None, kbps), "Unknown quality");
            assert_eq!(label(Locale::Pl, Some(" "), kbps), "Nieznana jakość");
        }
        assert_eq!(label(Locale::Pl, None, Some(256)), "256 kb/s");
    }

    #[test]
    fn hints_say_source_average_or_transcode_without_judging_sound() {
        for l in Locale::ALL {
            let source = source_hint(l);
            assert!(!source.is_empty());
            let original = stream_hint(l, &info("original", "flac", 1087, Some(("flac", 1087))));
            assert!(!original.is_empty() && original != source);
        }
        let mp3 = info("medium", "mp3", 192, Some(("flac", 1087)));
        assert_eq!(
            stream_hint(Locale::En, &mp3),
            "Transcoded to MP3 · 192 kbps from the source file FLAC · 1087 kbps"
        );
        assert_eq!(
            stream_hint(Locale::Pl, &mp3),
            "Transkodowane do MP3 · 192 kb/s z pliku źródłowego FLAC · 1087 kb/s"
        );
        assert_eq!(stream_label(Locale::En, &mp3), "MP3 · 192 kbps");
    }

    #[test]
    fn a_late_answer_never_labels_the_next_track() {
        let mut now = NowQuality::begin(1, "a");
        assert_eq!(now.shown_for(Some("a")), Lookup::Loading);
        // Rapid skip: generation 2 for track b starts before a's answer arrives.
        now = NowQuality::begin(2, "b");
        assert!(!now.resolve(1, Lookup::Known(info("high", "mp3", 320, None))));
        assert_eq!(now.shown_for(Some("b")), Lookup::Loading);
        let b = info("original", "flac", 1087, Some(("flac", 1087)));
        assert!(now.resolve(2, Lookup::Known(b.clone())));
        assert_eq!(now.shown_for(Some("b")), Lookup::Known(b));
        // Never shown against another current item (queue moved before the next begin).
        assert_eq!(now.shown_for(Some("c")), Lookup::Hidden);
        assert_eq!(now.shown_for(None), Lookup::Hidden);
    }

    #[test]
    fn a_failed_lookup_is_unknown_and_a_reset_ignores_late_answers() {
        let mut now = NowQuality::begin(5, "a");
        assert!(now.resolve(5, Lookup::Unknown));
        assert_eq!(now.shown_for(Some("a")), Lookup::Unknown);
        // Sign-out: the player is reset; the pending answer for generation 5 is dropped.
        let mut out = NowQuality::default();
        assert!(!out.resolve(5, Lookup::Known(info("low", "mp3", 128, None))));
        assert_eq!(out.shown_for(Some("a")), Lookup::Hidden);
    }

    #[test]
    fn episodes_are_hidden_and_not_looked_up() {
        let mut now = NowQuality::begin(3, "podcast:s:e");
        assert_eq!(now.shown_for(Some("podcast:s:e")), Lookup::Hidden);
        assert!(!now.resolve(3, Lookup::Known(info("high", "mp3", 320, None))));
        assert_eq!(info_path("podcast:s:e"), None);
    }

    #[test]
    fn any_library_queue_item_is_looked_up_by_id_alone() {
        // A restored/radio/mix entry carries no quality; its id is all the lookup needs.
        assert_eq!(
            info_path("t1").as_deref(),
            Some("/api/library/tracks/t1/stream-info")
        );
    }

    #[test]
    fn the_audio_url_is_pinned_to_the_resolved_quality() {
        let medium = info("medium", "mp3", 192, Some(("flac", 1087)));
        let (url, lookup) = audio_source("t1", "tok", Some(medium.clone()));
        assert_eq!(
            url,
            "/api/library/tracks/t1/stream?quality=medium&token=tok"
        );
        assert_eq!(lookup, Lookup::Known(medium));
    }

    #[test]
    fn without_a_usable_answer_the_default_url_plays_and_the_label_is_unknown() {
        let default = "/api/library/tracks/t1/stream?token=tok".to_string();
        assert_eq!(
            audio_source("t1", "tok", None),
            (default.clone(), Lookup::Unknown)
        );
        // An unexpected quality name is never put in the URL nor shown.
        let odd = info("ultra&x=1", "mp3", 999, None);
        assert_eq!(
            audio_source("t1", "tok", Some(odd)),
            (default, Lookup::Unknown)
        );
    }
}
