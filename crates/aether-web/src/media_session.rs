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

/// Wraps `body` so it runs only where the Media Session API exists.
fn guarded(body: &str) -> String {
    format!("if ('mediaSession' in navigator && typeof MediaMetadata !== 'undefined') {{ {body} }}")
}

/// Sets (or with `None` clears) `navigator.mediaSession.metadata`.
pub fn metadata_script(meta: Option<&Metadata>) -> String {
    let Some(meta) = meta else {
        return guarded(
            "navigator.mediaSession.metadata = null; navigator.mediaSession.playbackState = \"none\";",
        );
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
    let data = json!({
        "title": meta.title,
        "artist": meta.artist,
        "album": meta.album,
        "artwork": artwork,
    });
    guarded(&format!(
        "const m = {data}; m.artwork = m.artwork.map((a) => ({{ ...a, src: new URL(a.src, location.origin).href }})); \
         navigator.mediaSession.metadata = new MediaMetadata(m);"
    ))
}

/// Sets `navigator.mediaSession.playbackState` (`playing`, `paused` or `none`).
pub fn state_script(state: &str) -> String {
    let state = match state {
        "playing" | "paused" => state,
        _ => "none",
    };
    guarded(&format!(
        "navigator.mediaSession.playbackState = \"{state}\";"
    ))
}

/// Tells the OS where playback stands, for its scrubber.
pub fn position_script(duration: f64, position: f64) -> String {
    if !(duration.is_finite() && duration > 0.0 && position.is_finite()) {
        return String::new();
    }
    let state = json!({
        "duration": duration,
        "playbackRate": 1,
        "position": position.clamp(0.0, duration),
    });
    guarded(&format!(
        "if ('setPositionState' in navigator.mediaSession) {{ try {{ navigator.mediaSession.setPositionState({state}); }} catch (e) {{}} }}"
    ))
}

/// Installs the action handlers once; each writes a command into the bridge input.
pub fn handlers_script() -> String {
    guarded(&format!(
        "const send = (command) => {{ const bridge = document.getElementById('{BRIDGE_ID}'); \
         if (!bridge) return; bridge.value = command; bridge.dispatchEvent(new Event('input', {{ bubbles: true }})); }}; \
         const set = (action, handler) => {{ try {{ navigator.mediaSession.setActionHandler(action, handler); }} catch (e) {{}} }}; \
         set('play', () => send('play')); \
         set('pause', () => send('pause')); \
         set('previoustrack', () => send('previous')); \
         set('nexttrack', () => send('next')); \
         set('seekbackward', (d) => send('seekby:' + -(d.seekOffset || 10))); \
         set('seekforward', (d) => send('seekby:' + (d.seekOffset || 10))); \
         set('seekto', (d) => {{ if (d.seekTime !== undefined) send('seekto:' + d.seekTime); }});"
    ))
}

/// Runs a script from this module in the page (nothing during SSR or native tests, or for an empty one).
/// `fetch`, not `exec`: a script ending in an assignment (`playbackState = "paused"`) makes `eval`
/// return that string, and `exec` panics on any value but null ("Expected null, got string").
pub fn run(script: String) {
    if script.is_empty() || !vertigo::get_driver().is_browser() {
        return;
    }
    let _ = vertigo::get_driver()
        .dom_access()
        .root("window")
        .call("eval", vec![vertigo::JsJson::String(script)])
        .fetch();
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
    fn scripts_are_guarded_and_carry_the_text_as_json() {
        let meta = Metadata {
            title: "Quote \" and </script>".into(),
            artist: "Ä".into(),
            album: "B".into(),
            artwork: Some("/c".into()),
        };
        let script = metadata_script(Some(&meta));
        assert!(
            script.starts_with("if ('mediaSession' in navigator"),
            "{script}"
        );
        assert!(script.contains("new MediaMetadata("), "{script}");
        // The title travels as a JSON string, escaped.
        assert!(script.contains(r#"Quote \" and </script>"#), "{script}");
        assert!(script.contains("512x512"), "{script}");
        let cleared = metadata_script(None);
        assert!(cleared.contains("metadata = null"), "{cleared}");
        assert!(state_script("paused").contains("playbackState = \"paused\""));
        assert!(state_script("bogus").contains("\"none\""));
        let pos = position_script(200.0, 250.0);
        assert!(pos.contains("setPositionState"), "{pos}");
        assert!(
            pos.contains("\"position\":200"),
            "the position never passes the end: {pos}"
        );
        assert_eq!(position_script(0.0, 3.0), "");
    }

    #[test]
    fn handlers_cover_the_upstream_actions() {
        let script = handlers_script();
        assert!(
            script.starts_with("if ('mediaSession' in navigator"),
            "{script}"
        );
        for action in [
            "play",
            "pause",
            "previoustrack",
            "nexttrack",
            "seekbackward",
            "seekforward",
            "seekto",
        ] {
            assert!(script.contains(&format!("'{action}'")), "{action}");
        }
        assert!(script.contains(BRIDGE_ID));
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
