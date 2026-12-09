use std::sync::Arc;
use std::time::Instant;

use aether_api::AppState;
use axum::extract::FromRef;
use uuid::Uuid;

use crate::auth::{DECRYPT_WARN_INTERVAL, PASSWORD_CACHE_TTL, PasswordCache, Throttle, make_dummy};
use crate::now_playing::NowPlaying;

/// What Subsonic handlers share.
#[derive(Clone)]
pub struct SubsonicCtx {
    pub app: AppState,
    /// Passwords that verified in the last 10 minutes (spec §5.3).
    pub password_cache: Arc<PasswordCache>,
    /// Limits the "cannot be decrypted" warning to one an hour per token.
    pub decrypt_warn: Arc<Throttle>,
    /// A ciphertext under the app cipher, decrypted by the spare token+salt rounds.
    pub dummy_secret: Arc<Vec<u8>>,
    /// What Subsonic players are playing right now (spec §6.3).
    pub now_playing: Arc<NowPlaying>,
}

impl SubsonicCtx {
    pub fn new(app: AppState) -> Self {
        let dummy_secret = Arc::new(make_dummy(&app.cipher));
        Self {
            app,
            password_cache: Arc::new(PasswordCache::new(PASSWORD_CACHE_TTL)),
            decrypt_warn: Arc::new(Throttle::new(DECRYPT_WARN_INTERVAL)),
            dummy_secret,
            now_playing: Arc::new(NowPlaying::new()),
        }
    }

    /// Records that a token was used ([`AppState::app_token_used`]).
    pub fn token_used(&self, key_id: Uuid, now: Instant) {
        self.app.app_token_used(key_id, now);
    }
}

impl FromRef<SubsonicCtx> for AppState {
    fn from_ref(ctx: &SubsonicCtx) -> AppState {
        ctx.app.clone()
    }
}
