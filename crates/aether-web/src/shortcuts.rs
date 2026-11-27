//! Global playback shortcuts (upstream `hooks/useKeyboardShortcuts.ts`): Space plays or pauses, ←/→ seek
//! 10 s, ↑/↓ change the volume by 10 %, M mutes, N and P skip, S shuffles. Nothing fires while typing in a
//! field, and (unlike upstream) not with Ctrl, Alt or Meta held, nor Space on a focused button or link,
//! which Space activates itself.

/// What a shortcut does to the player.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shortcut {
    TogglePlay,
    SeekBy(f64),
    VolumeBy(f64),
    ToggleMute,
    Next,
    Previous,
    ToggleShuffle,
}

/// The pressed key with its modifiers (vertigo's `KeyDownEvent` fields).
#[derive(Debug, Clone, Copy, Default)]
pub struct Press<'a> {
    pub key: &'a str,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
}

/// The focused element when the key went down: its tag name, `isContentEditable` and `role`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Focus<'a> {
    pub tag: &'a str,
    pub editable: bool,
    pub role: &'a str,
}

/// Typing into a field: text inputs, sliders, text areas, selects and editable content keep their keys.
pub fn is_typing(focus: &Focus) -> bool {
    focus.editable
        || ["INPUT", "TEXTAREA", "SELECT"]
            .iter()
            .any(|tag| focus.tag.eq_ignore_ascii_case(tag))
}

/// A control that Space activates itself (a button, link, disclosure or ARIA widget of that kind).
fn activated_by_space(focus: &Focus) -> bool {
    ["BUTTON", "A", "SUMMARY"]
        .iter()
        .any(|tag| focus.tag.eq_ignore_ascii_case(tag))
        || [
            "button", "link", "checkbox", "switch", "tab", "menuitem", "option", "radio",
        ]
        .contains(&focus.role)
}

/// The shortcut for `press`, if any. `episode`: a podcast episode plays (N, P and S are for tracks).
pub fn shortcut(press: &Press, focus: &Focus, episode: bool) -> Option<Shortcut> {
    if is_typing(focus) || press.ctrl || press.alt || press.meta {
        return None;
    }
    let track = !episode;
    match press.key {
        " " if activated_by_space(focus) => None,
        " " => Some(Shortcut::TogglePlay),
        "ArrowRight" => Some(Shortcut::SeekBy(10.0)),
        "ArrowLeft" => Some(Shortcut::SeekBy(-10.0)),
        "ArrowUp" => Some(Shortcut::VolumeBy(10.0)),
        "ArrowDown" => Some(Shortcut::VolumeBy(-10.0)),
        "m" | "M" => Some(Shortcut::ToggleMute),
        "n" | "N" if track => Some(Shortcut::Next),
        // Shift+P is left alone, as upstream.
        "p" | "P" if track && !press.shift => Some(Shortcut::Previous),
        "s" | "S" if track => Some(Shortcut::ToggleShuffle),
        _ => None,
    }
}

/// Whether the browser's own action for the key (scrolling, a click) is suppressed once it fired.
pub fn prevents_default(key: &str) -> bool {
    matches!(
        key,
        " " | "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: &str) -> Press<'_> {
        Press {
            key,
            ..Press::default()
        }
    }

    fn body() -> Focus<'static> {
        Focus {
            tag: "BODY",
            ..Focus::default()
        }
    }

    #[test]
    fn each_key_maps_like_upstream() {
        let on = |k| shortcut(&key(k), &body(), false);
        assert_eq!(on(" "), Some(Shortcut::TogglePlay));
        assert_eq!(on("ArrowRight"), Some(Shortcut::SeekBy(10.0)));
        assert_eq!(on("ArrowLeft"), Some(Shortcut::SeekBy(-10.0)));
        assert_eq!(on("ArrowUp"), Some(Shortcut::VolumeBy(10.0)));
        assert_eq!(on("ArrowDown"), Some(Shortcut::VolumeBy(-10.0)));
        assert_eq!(on("m"), Some(Shortcut::ToggleMute));
        assert_eq!(on("N"), Some(Shortcut::Next));
        assert_eq!(on("p"), Some(Shortcut::Previous));
        assert_eq!(on("s"), Some(Shortcut::ToggleShuffle));
        assert_eq!(on("x"), None);
        assert_eq!(on("Enter"), None);
    }

    #[test]
    fn nothing_fires_while_typing() {
        for (tag, editable) in [
            ("INPUT", false),
            ("input", false),
            ("TEXTAREA", false),
            ("SELECT", false),
            ("DIV", true),
        ] {
            let focus = Focus {
                tag,
                editable,
                role: "",
            };
            assert!(is_typing(&focus), "{tag}");
            for k in [" ", "ArrowLeft", "m", "n", "p", "s"] {
                assert_eq!(shortcut(&key(k), &focus, false), None, "{tag} {k}");
            }
        }
        assert!(!is_typing(&body()));
    }

    #[test]
    fn modified_keys_are_left_to_the_browser() {
        let with = |ctrl, alt, meta| Press {
            key: "p",
            ctrl,
            alt,
            meta,
            ..Press::default()
        };
        assert_eq!(shortcut(&with(true, false, false), &body(), false), None);
        assert_eq!(shortcut(&with(false, true, false), &body(), false), None);
        assert_eq!(shortcut(&with(false, false, true), &body(), false), None);
        let shift_p = Press {
            key: "P",
            shift: true,
            ..Press::default()
        };
        assert_eq!(shortcut(&shift_p, &body(), false), None);
        let shift_m = Press {
            key: "M",
            shift: true,
            ..Press::default()
        };
        assert_eq!(
            shortcut(&shift_m, &body(), false),
            Some(Shortcut::ToggleMute)
        );
    }

    #[test]
    fn space_on_a_focused_control_activates_the_control() {
        for (tag, role) in [
            ("BUTTON", ""),
            ("A", ""),
            ("SUMMARY", ""),
            ("DIV", "button"),
        ] {
            let focus = Focus {
                tag,
                editable: false,
                role,
            };
            assert_eq!(shortcut(&key(" "), &focus, false), None, "{tag}");
            // Other shortcuts still work from a focused button.
            assert_eq!(shortcut(&key("n"), &focus, false), Some(Shortcut::Next));
        }
    }

    #[test]
    fn skip_and_shuffle_keys_are_for_tracks() {
        for k in ["n", "p", "s"] {
            assert_eq!(shortcut(&key(k), &body(), true), None, "{k}");
        }
        assert_eq!(
            shortcut(&key("ArrowRight"), &body(), true),
            Some(Shortcut::SeekBy(10.0))
        );
    }

    #[test]
    fn space_and_arrows_do_not_scroll_the_page_once_used() {
        for k in [" ", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"] {
            assert!(prevents_default(k), "{k}");
        }
        assert!(!prevents_default("m"));
    }
}
