//! The `/api` HTTP surface the frontend talks to. Thin: logic lives in the domain crates.

pub mod alerts;
pub mod auth;
pub mod error;
pub mod events;
pub mod extract;
pub mod kids;
pub mod login_limit;
pub mod media;
pub mod mood_counts;
pub mod radio;
pub mod range;
pub mod rate_limit;
mod routes;
pub mod sessions;
pub mod soulseek;
pub mod soulseek_album;
pub mod state;
pub mod throttle;
pub mod update_check;
pub mod vibe_cache;

pub use routes::router;
pub use state::{AppState, LibraryServices};

/// Ends the open event streams and pending tickets of every profile of an account. Call after
/// bumping its `token_version` (or deleting it).
pub fn revoke_sessions(state: &AppState, account: aether_core::profile::AccountId) {
    state.sse.revoke_account(account);
    state
        .events
        .publish(aether_core::events::Event::revoke_account(account));
}

/// Ends the open event streams and pending tickets of one profile. Call after deleting it; its
/// siblings keep theirs.
pub fn revoke_profile_sessions(state: &AppState, profile: aether_core::profile::ProfileId) {
    state.sse.revoke_profile(profile);
    state
        .events
        .publish(aether_core::events::Event::revoke_profile(profile));
}
