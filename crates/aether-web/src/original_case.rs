//! Owner decision: text is shown as authored. Artist, album and track names keep their tagged case, and
//! the interface keeps the case of its catalogue. Neither the stylesheet nor the display code lowercases.

use crate::i18n::{Locale, play_named};

const TITLE: &str = "AC/DC – Back In Black";

#[test]
fn the_stylesheets_never_lowercase_text() {
    // Split so that Tailwind, which scans this file for class names, does not emit that utility.
    let lower = concat!("lower", "case");
    for (name, css) in [
        ("aether-base.css", include_str!("../assets/aether-base.css")),
        ("aether.css", include_str!("../assets/aether.css")),
        ("themes.css", include_str!("../assets/themes.css")),
    ] {
        assert!(!css.contains(lower), "{name} lowercases text");
    }
}

#[test]
fn display_code_never_lowercases_what_it_shows() {
    // Sorting, matching and stored codes may normalise case; these files only display text.
    for (name, src) in [
        ("components.rs", include_str!("components.rs")),
        ("tracklist.rs", include_str!("tracklist.rs")),
        ("pages/album.rs", include_str!("pages/album.rs")),
        ("player.rs", include_str!("player.rs")),
        ("shell.rs", include_str!("shell.rs")),
        ("prefs.rs", include_str!("prefs.rs")),
        ("i18n.rs", include_str!("i18n.rs")),
    ] {
        assert!(!src.contains(".to_lowercase()"), "{name} lowercases text");
    }
}

#[test]
fn a_mixed_case_title_is_named_verbatim() {
    assert_eq!(play_named(Locale::En, TITLE), "Play AC/DC – Back In Black");
    assert_eq!(
        play_named(Locale::Pl, TITLE),
        "Odtwórz: AC/DC – Back In Black"
    );
}
