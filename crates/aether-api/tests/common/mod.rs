#![allow(dead_code)]
pub mod library;
pub mod mix_keys;

use aether_api::AppState;
use aether_db::PgPool;
use aether_db::users::{self, Registration, User};
use axum_test::TestServer;
use uuid::Uuid;

pub const SECRET: &str = "test-secret";

pub fn state(pool: PgPool) -> AppState {
    AppState::new(pool, SECRET)
}

pub fn server(pool: PgPool) -> TestServer {
    TestServer::new(aether_api::router(state(pool))).unwrap()
}

/// A user created straight in the DB (password "password1"), plus an access token for them.
pub async fn user_with_token(state: &AppState, name: &str) -> (User, String) {
    sqlx::query("UPDATE system_settings SET registration_open = true")
        .execute(&state.pool)
        .await
        .unwrap();
    let hash = aether_core::auth::hash_password("password1");
    let Registration::Created(user) = users::register(&state.pool, Uuid::now_v7(), name, &hash)
        .await
        .unwrap()
    else {
        panic!("registration failed")
    };
    let token = session_token(state, &user, user.main_profile()).await;
    (user, token)
}

/// An access token of a real sign-in session of `user` as `profile`: a token without a session
/// is refused where a route hands out a new one (audit quality A-3).
#[allow(dead_code)]
pub async fn session_token(
    state: &AppState,
    user: &User,
    profile: aether_core::profile::ProfileId,
) -> String {
    let owner = aether_api::sessions::Owner {
        account: user.account(),
        profile,
        username: &user.username,
        role: &user.role,
        token_version: user.token_version,
    };
    aether_api::sessions::start(state, &owner, &axum::http::HeaderMap::new())
        .await
        .unwrap()
        .access
}

#[allow(unused_imports)]
pub use aether_test_support::require_ffmpeg;

/// A stream token from `POST /api/auth/stream-ticket`: the only kind a media URL's `?token=` takes (D-389).
pub async fn media_token(server: &axum_test::TestServer, access: &str) -> String {
    let res = server
        .post("/api/auth/stream-ticket")
        .authorization_bearer(access)
        .await;
    res.assert_status_ok();
    res.json::<serde_json::Value>()["token"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Upstream's refresh JWT (`type: refresh`) for `user`, signed with the test secret: Aether's
/// refresh tokens are opaque, so this must never authenticate.
#[allow(dead_code)]
pub fn upstream_refresh_jwt(user: &User) -> String {
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &serde_json::json!({
            "userId": user.id, "tokenVersion": user.token_version, "type": "refresh",
            "iat": now, "exp": now + 3600,
        }),
        &jsonwebtoken::EncodingKey::from_secret(SECRET.as_bytes()),
    )
    .unwrap()
}
