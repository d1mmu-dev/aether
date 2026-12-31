//! aether-web: Aether's Rust/WASM frontend (vertigo). See README.md.

mod alerts;
mod api;
mod app;
mod auth;
mod brand;
mod breadcrumbs;
mod carousel;
mod components;
mod country;
mod equalizer;
mod favorites;
mod i18n;
mod icons;
#[rustfmt::skip]
mod icons_data;
mod kids_allow;
mod library_delete;
mod library_moods;
mod lyrics;
mod media_session;
mod media_token;
mod metadata_editor;
#[cfg(test)]
mod original_case;
mod pages;
mod play_count;
mod player;
mod position;
mod prefs;
mod quality;
mod queue_edit;
mod queue_panel;
mod route;
mod server_names;
mod shell;
mod shortcuts;
mod station;
mod style;
mod theme;
mod tracklist;
mod ui;
mod whats_new;

use vertigo::{DomNode, main};

#[main]
fn app() -> DomNode {
    app::render()
}
