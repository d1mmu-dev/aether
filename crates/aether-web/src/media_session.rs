//! The OS media controls (upstream `hooks/useMediaSession.ts`): the lock screen and media keys show the
//! playing entry (title, artist, album and cover as tagged) and drive the player. The browser side is plain
//! scripts guarded for browsers without `navigator.mediaSession`; its action handlers write a command into
//! a hidden bridge input that the player listens to, so no JavaScript closure has to reach Rust.

use aether_api_types::playback_state::QueueItem;
use serde_json::json;

use crate::i18n::{Locale, Msg};
use crate::player::episode_ids;

/// The bridge input's element id.
pub const BRIDGE_ID: &str = "aether-media-session";

/// Cover sizes offered to the OS (upstream `ARTWORK_SIZES`).
const ARTWORK_SIZES: [u32; 6] = [96, 128, 192, 256, 384, 512];

/// What the lock screen shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// A same-origin or absolute cover URL; the script makes it absolute.
    pub artwork: Option<String>,
}

/// The metadata for `item`; `cover` is its cover URL (512 px). Names stay as tagged; only the fallbacks for
/// a missing artist or album, and an episode's "Podcast" album, are interface text.
pub fn metadata(item: &QueueItem, cover: Option<String>, locale: Locale) -> Metadata {
    let artist = item
        .artist
        .as_ref()
        .map(|a| a.name.clone())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| Msg::UnknownArtist.text(locale).to_owned());
    let album = if episode_ids(&item.id).is_some() {
        Msg::PodcastAlbum.text(locale).to_owned()
    } else {
        item.album
            .as_ref()
            .map(|a| a.title.clone())
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| Msg::UnknownAlbum.text(locale).to_owned())
    };
    Metadata {
        title: item.title.clone(),
        artist,
        album,
        artwork: cover,
    }
}

/// The `navigator.mediaSession.metadata` to set (`null` clears it): artwork in every OS size.
pub fn metadata_json(meta: Option<&Metadata>) -> serde_json::Value {
    let Some(meta) = meta else {
        return serde_json::Value::Null;
    };
    let artwork: Vec<_> = meta
        .artwork
        .iter()
        .flat_map(|src| {
            ARTWORK_SIZES.iter().map(move |size| {
                json!({ "src": src, "sizes": format!("{size}x{size}"), "type": "image/jpeg" })
            })
        })
        .collect();
    json!({
        "title": meta.title,
        "artist": meta.artist,
        "album": meta.album,
        "artwork": artwork,
    })
}

/// `navigator.mediaSession.playbackState`: `playing`, `paused` or `none`.
pub fn playback_state(state: &str) -> &'static str {
    match state {
        "playing" => "playing",
        "paused" => "paused",
        _ => "none",
    }
}

/// Where playback stands, for the OS scrubber; `None` without a known duration.
pub fn position(duration: f64, position: f64) -> Option<serde_json::Value> {
    (duration.is_finite() && duration > 0.0 && position.is_finite()).then(|| {
        json!({
            "duration": duration,
            "playbackRate": 1,
            "position": position.clamp(0.0, duration),
        })
    })
}

/// Sets the metadata (`aether.mediaMetadata`; nothing in SSR or tests).
pub fn set_metadata(meta: Option<&Metadata>) {
    crate::ui::bridge("mediaMetadata", vec![to_js(metadata_json(meta))]);
}

pub fn set_state(state: &str) {
    crate::ui::bridge("mediaState", vec![crate::ui::js(playback_state(state))]);
}

pub fn set_position(duration: f64, at: f64) {
    if let Some(state) = position(duration, at) {
        crate::ui::bridge("mediaPosition", vec![to_js(state)]);
    }
}

/// Installs the action handlers once; each writes a command into the bridge input.
pub fn install_handlers() {
    crate::ui::bridge("mediaHandlers", vec![crate::ui::js(BRIDGE_ID)]);
}

/// A JSON value as text: `bridge.js` reads it with `JSON.parse`, never as code.
fn to_js(value: serde_json::Value) -> vertigo::JsJson {
    crate::ui::js(value.to_string())
}

/// A media-session action as the player applies it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaAction {
    Play,
    Pause,
    Previous,
    Next,
    SeekBy(f64),
    SeekTo(f64),
}

/// Reads a bridge command (`play`, `pause`, `previous`, `next`, `seekby:<s>`, `seekto:<s>`).
pub fn parse_command(command: &str) -> Option<MediaAction> {
    let seconds = |text: &str| text.parse::<f64>().ok().filter(|s| s.is_finite());
    match command {
        "play" => Some(MediaAction::Play),
        "pause" => Some(MediaAction::Pause),
        "previous" => Some(MediaAction::Previous),
        "next" => Some(MediaAction::Next),
        _ => {
            if let Some(by) = command.strip_prefix("seekby:") {
                seconds(by).map(MediaAction::SeekBy)
            } else if let Some(to) = command.strip_prefix("seekto:") {
                seconds(to).filter(|s| *s >= 0.0).map(MediaAction::SeekTo)
            } else {
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aether_api_types::playback_state::{QueueAlbum, QueueArtist};

    fn track() -> QueueItem {
        QueueItem {
            id: "t1".into(),
            title: "Song of the DAY (Live)".into(),
            duration: 200.0,
            artist: Some(QueueArtist {
                id: "a1".into(),
                name: "the xx".into(),
            }),
            album: Some(QueueAlbum {
                id: "al1".into(),
                title: "XX — Deluxe".into(),
                cover_art: Some("c1".into()),
            }),
        }
    }

    #[test]
    fn a_track_shows_its_tags_in_their_own_case() {
        let meta = metadata(&track(), Some("/api/cover?size=512".into()), Locale::En);
        assert_eq!(meta.title, "Song of the DAY (Live)");
        assert_eq!(meta.artist, "the xx");
        assert_eq!(meta.album, "XX — Deluxe");
        assert_eq!(meta.artwork.as_deref(), Some("/api/cover?size=512"));
    }

    #[test]
    fn missing_tags_fall_back_to_translated_text() {
        let mut item = track();
        item.artist = None;
        item.album = None;
        let meta = metadata(&item, None, Locale::Pl);
        assert_eq!(meta.artist, Msg::UnknownArtist.text(Locale::Pl));
        assert_eq!(meta.album, Msg::UnknownAlbum.text(Locale::Pl));
        assert_eq!(meta.artwork, None);
    }

    #[test]
    fn an_episode_shows_its_show_and_podcast() {
        let mut item = track();
        item.id = crate::player::episode_item_id("show", "ep");
        item.artist = Some(QueueArtist {
            id: "show".into(),
            name: "My Show".into(),
        });
        let meta = metadata(&item, None, Locale::En);
        assert_eq!(meta.artist, "My Show");
        assert_eq!(meta.album, Msg::PodcastAlbum.text(Locale::En));
    }

    #[test]
    fn the_os_gets_every_cover_size_and_a_clamped_position() {
        let meta = Metadata {
            title: "Quote \" and </script>".into(),
            artist: "Ä".into(),
            album: "B".into(),
            artwork: Some("/c".into()),
        };
        let m = metadata_json(Some(&meta));
        assert_eq!(m["title"], "Quote \" and </script>");
        assert_eq!(m["artwork"].as_array().unwrap().len(), ARTWORK_SIZES.len());
        assert_eq!(m["artwork"][5]["sizes"], "512x512");
        assert!(metadata_json(None).is_null());
        assert_eq!(playback_state("paused"), "paused");
        assert_eq!(playback_state("bogus"), "none");
        assert_eq!(position(200.0, 250.0).unwrap()["position"], 200.0);
        assert_eq!(position(0.0, 3.0), None);
    }

    #[test]
    fn bridge_commands_parse_into_actions() {
        assert_eq!(parse_command("play"), Some(MediaAction::Play));
        assert_eq!(parse_command("pause"), Some(MediaAction::Pause));
        assert_eq!(parse_command("previous"), Some(MediaAction::Previous));
        assert_eq!(parse_command("next"), Some(MediaAction::Next));
        assert_eq!(
            parse_command("seekby:-10"),
            Some(MediaAction::SeekBy(-10.0))
        );
        assert_eq!(
            parse_command("seekto:42.5"),
            Some(MediaAction::SeekTo(42.5))
        );
        assert_eq!(parse_command("seekto:NaN"), None);
        assert_eq!(parse_command("seekto:-1"), None);
        assert_eq!(parse_command("rm -rf"), None);
        assert_eq!(parse_command(""), None);
    }
}
