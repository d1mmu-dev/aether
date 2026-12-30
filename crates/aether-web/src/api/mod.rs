//! The fetch layer: `serde_json` <-> vertigo's `JsJson` ([`codec`]) and the typed client ([`client`]).

pub mod app_tokens;
pub mod client;
pub mod codec;
pub mod discover;
pub mod duplicates;
pub mod home;
pub mod identification;
pub mod library;
pub mod library_health;
pub mod mixes;
pub mod organizer;
pub mod playlists;
pub mod podcasts;
pub mod profiles;
pub mod radio;
pub mod soulseek;
pub mod soulseek_account;
pub mod soulseek_network;
pub mod stats;
pub mod system_settings;
pub mod vibe;
pub mod whats_new;
