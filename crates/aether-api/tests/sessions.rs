//! Sign-in sessions (audit A-2, A-3, A-6) and the profile PIN (A-1): the refresh cookie, rotation
//! and reuse, sign-out, signing out everywhere, and locked profile switches.

mod common;

use aether_core::profile::ProfileKind;
use aether_db::profiles::{self, NewProfile};
use axum::http::StatusCode;
use axum_test::{TestResponse, TestServer};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn login(server: &TestServer, name: &str) -> TestResponse {
    server
        .post("/api/auth/login")
        .json(&json!({ "username": name, "password": "password1" }))
        .await
}

/// The refresh cookie's value from a response's `Set-Cookie`.
fn cookie(res: &TestResponse) -> Option<String> {
    res.headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| v.strip_prefix("aether_refresh="))
        .map(|v| v.split(';').next().unwrap().to_owned())
}

async fn refresh_with_cookie(server: &TestServer, value: &str) -> TestResponse {
    server
        .post("/api/auth/refresh")
        .add_header("cookie", format!("aether_refresh={value}"))
        .await
}

async fn me(server: &TestServer, token: &str) -> StatusCode {
    server
        .get("/api/auth/me")
        .authorization_bearer(token)
        .await
        .status_code()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_refresh_cookie_is_http_only_and_rotates(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let res = login(&server, "ana").await;
    res.assert_status_ok();
    let header = res.header("set-cookie");
    let header = header.to_str().unwrap();
    assert!(header.contains("HttpOnly"), "{header}");
    assert!(header.contains("SameSite=Strict"), "{header}");
    assert!(header.contains("Path=/api/auth"), "{header}");
    let first = cookie(&res).unwrap();

    let res = refresh_with_cookie(&server, &first).await;
    res.assert_status_ok();
    let body: Value = res.json();
    // A cookie client never sees a refresh token in the body (page script cannot read it).
    assert!(body.get("refreshToken").is_none());
    assert_eq!(
        me(&server, body["token"].as_str().unwrap()).await,
        StatusCode::OK
    );
    let second = cookie(&res).unwrap();
    assert_ne!(first, second);

    // Within the grace period the replaced cookie still gets an access token, without rotating.
    let res = refresh_with_cookie(&server, &first).await;
    res.assert_status_ok();
    assert!(cookie(&res).is_none());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_replaced_token_used_later_ends_the_session(pool: PgPool) {
    let state = common::state(pool.clone());
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let body: Value = login(&server, "ana").await.json();
    let (token, old) = (
        body["token"].as_str().unwrap().to_owned(),
        body["refreshToken"].as_str().unwrap().to_owned(),
    );
    let next: Value = server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": old }))
        .await
        .json();
    let next = next["refreshToken"].as_str().unwrap().to_owned();
    // Past the grace period.
    sqlx::query("UPDATE auth_sessions SET rotated_at = now() - interval '1 hour'")
        .execute(&pool)
        .await
        .unwrap();
    server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": old }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    // The thief's use ended the session for everyone holding it.
    server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": next }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(me(&server, &token).await, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn sign_out_ends_the_session_at_once(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let res = login(&server, "ana").await;
    let token = res.json::<Value>()["token"].as_str().unwrap().to_owned();
    let refresh = cookie(&res).unwrap();
    let other: Value = login(&server, "ana").await.json();
    let other = other["token"].as_str().unwrap().to_owned();

    let res = server
        .post("/api/auth/logout")
        .authorization_bearer(&token)
        .add_header("cookie", format!("aether_refresh={refresh}"))
        .await;
    res.assert_status_ok();
    assert_eq!(cookie(&res).as_deref(), Some(""), "the cookie is cleared");
    assert_eq!(me(&server, &token).await, StatusCode::UNAUTHORIZED);
    refresh_with_cookie(&server, &refresh)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    // Another sign-in is untouched.
    assert_eq!(me(&server, &other).await, StatusCode::OK);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn signing_out_everywhere_ends_every_session(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let a: Value = login(&server, "ana").await.json();
    let b: Value = login(&server, "ana").await.json();
    let a = a["token"].as_str().unwrap().to_owned();
    let b_refresh = b["refreshToken"].as_str().unwrap().to_owned();
    let b = b["token"].as_str().unwrap().to_owned();
    server
        .post("/api/auth/logout-all")
        .authorization_bearer(&a)
        .await
        .assert_status_ok();
    assert_eq!(me(&server, &a).await, StatusCode::UNAUTHORIZED);
    assert_eq!(me(&server, &b).await, StatusCode::UNAUTHORIZED);
    server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": b_refresh }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_password_change_keeps_this_sign_in_only(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let mine: Value = login(&server, "ana").await.json();
    let theirs: Value = login(&server, "ana").await.json();
    let res = server
        .post("/api/auth/change-password")
        .authorization_bearer(mine["token"].as_str().unwrap())
        .json(&json!({ "currentPassword": "password1", "newPassword": "password2" }))
        .await;
    res.assert_status_ok();
    let fresh = res.json::<Value>()["token"].as_str().unwrap().to_owned();
    assert_eq!(me(&server, &fresh).await, StatusCode::OK);
    // This sign-in's refresh token goes on; the other's ended.
    server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": mine["refreshToken"] }))
        .await
        .assert_status_ok();
    server
        .post("/api/auth/refresh")
        .json(&json!({ "refreshToken": theirs["refreshToken"] }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_cross_site_cookie_refresh_is_refused(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let refresh = cookie(&login(&server, "ana").await).unwrap();
    server
        .post("/api/auth/refresh")
        .add_header("cookie", format!("aether_refresh={refresh}"))
        .add_header("host", "music.example")
        .add_header("origin", "https://evil.example")
        .await
        .assert_status(StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn locked_switches_need_the_password_or_the_pin(pool: PgPool) {
    let state = common::state(pool);
    let (user, _) = common::user_with_token(&state, "ana").await;
    let mut kids = None;
    for (name, kind) in [
        ("Kids", ProfileKind::Kids),
        ("Guest", ProfileKind::Standard),
    ] {
        let made = profiles::create(
            &state.pool,
            user.account(),
            NewProfile {
                name: name.into(),
                kind,
                avatar: None,
            },
        )
        .await
        .unwrap()
        .unwrap();
        if kind == ProfileKind::Kids {
            kids = Some(made);
        }
    }
    let kids = kids.unwrap();
    let all = profiles::list(&state.pool, user.account()).await.unwrap();
    let guest = all.iter().find(|p| p.name == "Guest").unwrap().id;
    let main = user.main_profile();
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let body: Value = login(&server, "ana").await.json();
    let main_token = body["token"].as_str().unwrap().to_owned();
    let switch = |token: String, to: aether_core::profile::ProfileId, body: Value| {
        let server = &server;
        async move {
            server
                .post(&format!("/api/profiles/{to}/switch"))
                .authorization_bearer(&token)
                .json(&body)
                .await
        }
    };

    // Main to Kids is free.
    let res = switch(main_token.clone(), kids.id, json!({})).await;
    res.assert_status_ok();
    let kids_token = res.json::<Value>()["token"].as_str().unwrap().to_owned();
    // Out of Kids, into main or another profile, is locked.
    for to in [main, guest] {
        // 403, not 401: a missing or wrong proof keeps the Kids session signed in.
        let res = switch(kids_token.clone(), to, json!({})).await;
        res.assert_status(StatusCode::FORBIDDEN);
        assert_eq!(res.json::<Value>()["code"], "PASSWORD_REQUIRED");
        let res = switch(kids_token.clone(), to, json!({ "password": "nope-nope" })).await;
        res.assert_status(StatusCode::FORBIDDEN);
        assert_eq!(res.json::<Value>()["code"], "WRONG_UNLOCK");
    }
    assert_eq!(me(&server, &kids_token).await, StatusCode::OK);
    let res = switch(kids_token.clone(), main, json!({ "password": "password1" })).await;
    res.assert_status_ok();
    let main_token = res.json::<Value>()["token"].as_str().unwrap().to_owned();

    // With a PIN, the PIN unlocks and the password no longer does.
    server
        .put("/api/profiles/pin")
        .authorization_bearer(&kids_token)
        .json(&json!({ "password": "password1", "pin": "2468" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .put("/api/profiles/pin")
        .authorization_bearer(&main_token)
        .json(&json!({ "password": "password1", "pin": "12" }))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    server
        .put("/api/profiles/pin")
        .authorization_bearer(&main_token)
        .json(&json!({ "password": "password1", "pin": "2468" }))
        .await
        .assert_status_ok();
    let listed: Value = server
        .get("/api/profiles")
        .authorization_bearer(&main_token)
        .await
        .json();
    assert_eq!(listed["hasPin"], true);
    let res = switch(main_token.clone(), kids.id, json!({})).await;
    let kids_token = res.json::<Value>()["token"].as_str().unwrap().to_owned();
    let res = switch(kids_token.clone(), main, json!({ "password": "password1" })).await;
    assert_eq!(res.json::<Value>()["code"], "PIN_REQUIRED");
    switch(kids_token.clone(), main, json!({ "pin": "1357" }))
        .await
        .assert_status(StatusCode::FORBIDDEN);
    switch(kids_token, main, json!({ "pin": "2468" }))
        .await
        .assert_status_ok();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_full_password_queue_refuses_at_once(pool: PgPool) {
    let state = common::state(pool);
    let mut held = Vec::new();
    while let Ok(permit) = state.password_work.clone().try_acquire_owned() {
        held.push(permit);
    }
    let mut waiting = Vec::new();
    for _ in 0..aether_api::state::MAX_PASSWORD_WAITING {
        let state = state.clone();
        waiting.push(tokio::spawn(async move {
            state.password_permit().await.map(drop)
        }));
    }
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    let refused = state.password_permit().await.unwrap_err();
    assert!(refused.is::<aether_api::state::PasswordQueueFull>());
    drop(held);
    for w in waiting {
        w.await.unwrap().unwrap();
    }
    drop(state.password_permit().await.unwrap());
}

/// Audit quality A-4: a media URL's stream token ends with the sign-in that asked for it.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_stream_token_ends_with_its_sign_in(pool: PgPool) {
    let state = common::state(pool);
    common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let token = login(&server, "ana").await.json::<Value>()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    let stream = common::media_token(&server, &token).await;
    let cover = format!(
        "/api/library/cover-art/{}?token={stream}",
        uuid::Uuid::now_v7()
    );
    // Signed in: the token is taken (no such album, so 404).
    server
        .get(&cover)
        .await
        .assert_status(StatusCode::NOT_FOUND);
    server
        .post("/api/auth/logout")
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    server
        .get(&cover)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// Security review D-4: an access token without a sign-in session (from before sessions existed,
/// or forged with a leaked secret) is refused everywhere, and never turned into a fresh one.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_token_without_a_session_is_refused(pool: PgPool) {
    let state = common::state(pool);
    let (ana, _) = common::user_with_token(&state, "ana").await;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let old = jsonwebtoken::encode(
        &jsonwebtoken::Header::new(jsonwebtoken::Algorithm::HS256),
        &json!({
            "userId": ana.id, "username": ana.username, "role": ana.role,
            "tokenVersion": ana.token_version, "iat": now, "exp": now + 3600,
        }),
        &jsonwebtoken::EncodingKey::from_secret(common::SECRET.as_bytes()),
    )
    .unwrap();
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let main = ana.main_profile().into_uuid();
    server
        .post(&format!("/api/profiles/{main}/switch"))
        .authorization_bearer(&old)
        .json(&json!({}))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .post("/api/auth/change-password")
        .authorization_bearer(&old)
        .json(&json!({ "currentPassword": "password1", "newPassword": "password2" }))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    server
        .get("/api/auth/me")
        .authorization_bearer(&old)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}
