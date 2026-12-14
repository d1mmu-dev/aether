use axum::Router;
use axum::routing::get;

use crate::error::ApiError;
use crate::state::AppState;

mod api_keys;
mod auth;
mod cover_art;
mod discover_artist;
mod enrichment;
mod events;
mod health;
mod library;
mod library_watch;
mod maintenance;
mod mixes;
pub(crate) mod notifications;
mod onboarding;
mod playback_state;
mod playlists;
mod plays;
mod podcasts;
mod profiles;
mod recommendations;
mod search;
mod search_discover;
mod settings;
mod soulseek;
#[cfg(target_os = "linux")]
mod soulseek_account;
mod soulseek_albums;
mod soulseek_downloads;
mod soulseek_network;
mod stats;
mod stubs;
mod system;
mod system_settings;
mod two_factor;
mod vibe;
mod vibe_encoding;
mod vibe_matching;
mod whats_new;

pub fn router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health::health))
        .merge(onboarding::routes())
        .merge(auth::routes())
        .merge(two_factor::routes())
        .merge(api_keys::routes())
        .merge(system::routes())
        .merge(stubs::routes())
        .merge(system_settings::routes())
        .merge(maintenance::routes())
        .merge(soulseek::routes())
        .merge(soulseek_downloads::routes())
        .merge(soulseek_albums::routes())
        .merge(discover_artist::routes())
        .merge(soulseek_network::routes())
        .merge(soulseek_account_routes())
        .merge(events::routes())
        .merge(enrichment::routes())
        .merge(cover_art::routes())
        .merge(library_watch::routes())
        .merge(library::routes())
        .merge(search::routes())
        .merge(search_discover::routes())
        .merge(plays::routes())
        .merge(stats::routes())
        .merge(playlists::routes())
        .merge(playback_state::routes())
        .merge(podcasts::routes())
        .merge(profiles::routes())
        .merge(settings::routes())
        .merge(notifications::routes())
        .merge(vibe::routes())
        .merge(mixes::routes())
        .merge(whats_new::routes())
        .merge(recommendations::routes())
        .fallback(|| async { ApiError::NotFound("Not found") });

    let api = api.layer(axum::middleware::from_fn_with_state(
        state.clone(),
        crate::kids::layer,
    ));
    Router::new()
        .route("/health", get(health::health))
        .nest("/api", api)
        .with_state(state)
}

#[cfg(target_os = "linux")]
fn soulseek_account_routes() -> Router<AppState> {
    soulseek_account::routes()
}

/// Account editing needs the Linux descriptor-anchored file writer; elsewhere the route is absent.
#[cfg(not(target_os = "linux"))]
fn soulseek_account_routes() -> Router<AppState> {
    Router::new()
}
