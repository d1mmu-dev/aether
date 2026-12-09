//! Two-factor sign-in (M8, D-391).
mod common;

use aether_core::totp;
use aether_db::PgPool;
use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};

fn now_step() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp() / totp::STEP_SECS
}

struct On {
    server: TestServer,
    token: String,
    secret: Vec<u8>,
    recovery: Vec<String>,
}

/// "ana" (password `password1`) with 2FA turned on through setup and enable.
async fn on(pool: PgPool) -> On {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let setup: Value = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&token)
        .await
        .json();
    assert!(
        setup["qrCode"]
            .as_str()
            .unwrap()
            .starts_with("data:image/svg+xml;base64,")
    );
    assert!(
        setup["otpauthUrl"]
            .as_str()
            .unwrap()
            .contains("issuer=Aether")
    );
    let secret = totp::secret_from_text(setup["secret"].as_str().unwrap()).unwrap();
    let res = server
        .post("/api/auth/2fa/enable")
        .authorization_bearer(&token)
        .json(&json!({ "token": totp::code_at(&secret, now_step()) , "password": "password1" }))
        .await;
    res.assert_status_ok();
    let answer: Value = res.json();
    let recovery: Vec<String> = serde_json::from_value(answer["recoveryCodes"].clone()).unwrap();
    assert_eq!(recovery.len(), 10);
    // Turning 2FA on ends the other tokens; the answer carries this sign-in's next one.
    let old = token;
    let token = answer["token"].as_str().unwrap().to_owned();
    server
        .get("/api/auth/me")
        .authorization_bearer(&old)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    On {
        server,
        token,
        secret,
        recovery,
    }
}

async fn login(server: &TestServer, token: Option<&str>) -> axum_test::TestResponse {
    let mut body = json!({ "username": "ana", "password": "password1" });
    if let Some(t) = token {
        body["token"] = json!(t);
    }
    server.post("/api/auth/login").json(&body).await
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn sign_in_asks_for_the_code_and_takes_each_code_once(pool: PgPool) {
    let o = on(pool).await;
    let status: Value = o
        .server
        .get("/api/auth/2fa/status")
        .authorization_bearer(&o.token)
        .await
        .json();
    assert_eq!(status, json!({ "enabled": true }));

    let res = login(&o.server, None).await;
    res.assert_status_ok();
    let body: Value = res.json();
    assert_eq!(
        (body["requires2FA"].clone(), body["code"].clone()),
        (json!(true), json!("2FA_REQUIRED"))
    );
    assert!(body.get("token").is_none());

    let res = login(&o.server, Some("000000")).await;
    res.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(res.json::<Value>()["code"], "INVALID_2FA_TOKEN");

    // The step that turned it on is spent; the next one signs in, once.
    let next = totp::code_at(&o.secret, now_step() + 1);
    let spaced = format!("{} {}", &next[..3], &next[3..]);
    let res = login(&o.server, Some(&spaced)).await;
    res.assert_status_ok();
    assert!(res.json::<Value>()["token"].is_string());
    login(&o.server, Some(&next))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    // An older step after a newer one is refused too.
    let older = totp::code_at(&o.secret, now_step());
    login(&o.server, Some(&older))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    // A recovery code works once, typed any way.
    let code = o.recovery[0].to_ascii_lowercase();
    let dashed = format!("{}-{}", &code[..8], &code[8..]);
    login(&o.server, Some(&dashed)).await.assert_status_ok();
    let res = login(&o.server, Some(&code)).await;
    res.assert_status(StatusCode::UNAUTHORIZED);
    assert_eq!(res.json::<Value>()["code"], "INVALID_RECOVERY_CODE");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn turning_off_and_new_codes_need_the_password_and_a_code(pool: PgPool) {
    let o = on(pool).await;
    let post = |path: &'static str, body: Value| {
        let (server, token) = (&o.server, o.token.clone());
        async move {
            server
                .post(path)
                .authorization_bearer(&token)
                .json(&body)
                .await
        }
    };
    let res = post(
        "/api/auth/2fa/recovery-codes",
        json!({ "password": "wrong", "token": o.recovery[1] }),
    )
    .await;
    res.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["error"], "Invalid password");
    let res = post(
        "/api/auth/2fa/recovery-codes",
        json!({ "password": "password1", "token": "123456" }),
    )
    .await;
    res.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["error"], "Invalid 2FA token");

    let res = post(
        "/api/auth/2fa/recovery-codes",
        json!({ "password": "password1", "token": o.recovery[1] }),
    )
    .await;
    res.assert_status_ok();
    let fresh: Vec<String> =
        serde_json::from_value(res.json::<Value>()["recoveryCodes"].clone()).unwrap();
    // The old list is gone.
    login(&o.server, Some(&o.recovery[2]))
        .await
        .assert_status(StatusCode::UNAUTHORIZED);

    let res = post(
        "/api/auth/2fa/disable",
        json!({ "password": "password1", "token": fresh[0] }),
    )
    .await;
    res.assert_status_ok();
    let res = login(&o.server, None).await;
    res.assert_status_ok();
    assert!(
        res.json::<Value>()["token"].is_string(),
        "no second step once it is off"
    );
    let res = post(
        "/api/auth/2fa/disable",
        json!({ "password": "password1", "token": fresh[1] }),
    )
    .await;
    assert_eq!(res.json::<Value>()["error"], "2FA is not enabled");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn setup_and_enable_guard_their_state(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    // No setup waiting.
    let res = server
        .post("/api/auth/2fa/enable")
        .authorization_bearer(&token)
        .json(&json!({ "token": "123456" , "password": "password1" }))
        .await;
    res.assert_status(StatusCode::BAD_REQUEST);
    assert!(
        res.json::<Value>()["error"]
            .as_str()
            .unwrap()
            .starts_with("Start setup again")
    );
    // A second setup replaces the first: a code for the first secret no longer enables.
    let first: Value = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&token)
        .await
        .json();
    let second: Value = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&token)
        .await
        .json();
    let first = totp::secret_from_text(first["secret"].as_str().unwrap()).unwrap();
    let second = totp::secret_from_text(second["secret"].as_str().unwrap()).unwrap();
    server
        .post("/api/auth/2fa/enable")
        .authorization_bearer(&token)
        .json(&json!({ "token": totp::code_at(&first, now_step()) , "password": "password1" }))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    let enabled = server
        .post("/api/auth/2fa/enable")
        .authorization_bearer(&token)
        .json(&json!({ "token": totp::code_at(&second, now_step()) , "password": "password1" }))
        .await;
    enabled.assert_status_ok();
    // Turning 2FA on ends the other sessions and hands this one a new token.
    let old = token;
    let token = enabled.json::<Value>()["token"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .get("/api/auth/me")
        .authorization_bearer(&old)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let res = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&token)
        .await;
    res.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["error"], "2FA is already enabled");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_admin_reset_turns_it_off_and_ends_sessions(pool: PgPool) {
    let state = common::state(pool);
    let (admin, admin_token) = common::user_with_token(&state, "root").await;
    let (ana, ana_token) = common::user_with_token(&state, "ana").await;
    assert_eq!(admin.role, "admin");
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let setup: Value = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&ana_token)
        .await
        .json();
    let secret = totp::secret_from_text(setup["secret"].as_str().unwrap()).unwrap();
    let enabled: Value = server
        .post("/api/auth/2fa/enable")
        .authorization_bearer(&ana_token)
        .json(&json!({ "token": totp::code_at(&secret, now_step()) , "password": "password1" }))
        .await
        .json();
    let ana_token = enabled["token"].as_str().unwrap().to_owned();
    let users: Value = server
        .get("/api/auth/users")
        .authorization_bearer(&admin_token)
        .await
        .json();
    let row = users
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == "ana")
        .unwrap()
        .clone();
    assert_eq!(row["twoFactorEnabled"], true);

    let path = format!("/api/auth/users/{}/reset-2fa", ana.id);
    server
        .post(&path)
        .authorization_bearer(&ana_token)
        .await
        .assert_status(StatusCode::FORBIDDEN);
    server
        .post(&path)
        .authorization_bearer(&admin_token)
        .await
        .assert_status_ok();
    server
        .get("/api/auth/me")
        .authorization_bearer(&ana_token)
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
    let res = login(&server, None).await;
    assert!(res.json::<Value>()["token"].is_string());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn turning_on_needs_the_password(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let setup: Value = server
        .post("/api/auth/2fa/setup")
        .authorization_bearer(&token)
        .await
        .json();
    let secret = totp::secret_from_text(setup["secret"].as_str().unwrap()).unwrap();
    for body in [
        json!({ "token": totp::code_at(&secret, now_step()) }),
        json!({ "token": totp::code_at(&secret, now_step()), "password": "wrong-pass" }),
    ] {
        server
            .post("/api/auth/2fa/enable")
            .authorization_bearer(&token)
            .json(&body)
            .await
            .assert_status(StatusCode::BAD_REQUEST);
    }
    let status: Value = server
        .get("/api/auth/2fa/status")
        .authorization_bearer(&token)
        .await
        .json();
    assert_eq!(status["enabled"], false);
}
