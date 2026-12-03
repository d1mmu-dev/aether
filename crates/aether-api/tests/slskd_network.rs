//! M7 (D-306): the admin's Soulseek network status and explicit connect/disconnect of the
//! configured slskd instance. slskd is a local stand-in on an ephemeral loopback port that
//! records every request (`NetConfig::for_tests`, real hosts refused). Pinned contract: slskd
//! 0.26.2 `GET /api/v0/application`, `PUT`/`DELETE /api/v0/server`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_api::AppState;
use aether_core::identify::IdentifySwitch;
use aether_core::profile::ProfileKind;
use aether_db::PgPool;
use aether_db::profiles::{self, NewProfile};
use aether_net::{Bases, Net, NetConfig};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum_test::TestServer;
use serde_json::{Value, json};

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    api_key: Option<String>,
}

/// slskd stand-in: `GET /api/v0/application` answers `state` (or `state_code`), the server
/// resource answers `command_code`.
#[derive(Clone)]
struct Stub {
    seen: Arc<Mutex<Vec<Seen>>>,
    state: Arc<Mutex<(u16, Value)>>,
    command_code: Arc<Mutex<u16>>,
    port: u16,
}

impl Stub {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    fn set_state(&self, code: u16, body: Value) {
        *self.state.lock().unwrap() = (code, body);
    }
    fn set_command(&self, code: u16) {
        *self.command_code.lock().unwrap() = code;
    }
}

async fn stub() -> Stub {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let state = Arc::new(Mutex::new((200, app_state("Disconnected", None, false))));
    let command_code = Arc::new(Mutex::new(200));
    let (log, st, cc) = (seen.clone(), state.clone(), command_code.clone());
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, _body: Bytes| {
            let (log, st, cc) = (log.clone(), st.clone(), cc.clone());
            async move {
                log.lock().unwrap().push(Seen {
                    method: method.to_string(),
                    target: uri.to_string(),
                    api_key: headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string),
                });
                let r: Response = if uri.path() == "/api/v0/application" && method == Method::GET {
                    let (code, body) = st.lock().unwrap().clone();
                    (
                        StatusCode::from_u16(code).unwrap(),
                        [(header::CONTENT_TYPE, "application/json")],
                        body.to_string(),
                    )
                        .into_response()
                } else if uri.path() == "/api/v0/server" {
                    StatusCode::from_u16(*cc.lock().unwrap())
                        .unwrap()
                        .into_response()
                } else {
                    StatusCode::NOT_FOUND.into_response()
                };
                r
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub {
        seen,
        state,
        command_code,
        port,
    }
}

fn app_state(flags: &str, username: Option<&str>, watchdog: bool) -> Value {
    let has = |f: &str| flags.split(", ").any(|x| x == f);
    json!({
        "pendingReconnect": false,
        "server": {
            "address": "vps.slsknet.org:2271", "state": flags,
            "isConnected": has("Connected"), "isConnecting": has("Connecting"),
            "isLoggedIn": has("LoggedIn"), "isLoggingIn": has("LoggingIn"),
        },
        "connectionWatchdog": { "isEnabled": watchdog, "isAttemptingConnection": watchdog },
        "user": { "username": username },
    })
}

fn net(pool: &PgPool) -> Arc<Net> {
    Arc::new(Net::new(
        NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
        pool.clone(),
        IdentifySwitch::new(false, true),
    ))
}

struct Env {
    server: TestServer,
    state: AppState,
    admin: String,
    member: String,
    user: aether_db::users::User,
}

async fn setup(pool: PgPool, with_net: bool) -> Env {
    let mut state = common::state(pool.clone());
    if with_net {
        state = state.with_net(net(&pool));
    }
    let (user, admin) = common::user_with_token(&state, "ana").await;
    let (_, member) = common::user_with_token(&state, "ben").await;
    let server = TestServer::new(aether_api::router(state.clone())).unwrap();
    Env {
        server,
        state,
        admin,
        member,
        user,
    }
}

async fn save(env: &Env, body: Value) {
    let res = env
        .server
        .post("/api/system-settings")
        .authorization_bearer(&env.admin)
        .json(&body)
        .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
}

async fn configure(env: &Env, url: &str, key: Option<&str>) {
    let mut body = json!({ "soulseekEnabled": true, "slskdUrl": url });
    if let Some(key) = key {
        body["slskdApiKey"] = json!(key);
    }
    save(env, body).await;
}

async fn status(env: &Env, token: &str) -> axum_test::TestResponse {
    env.server
        .get("/api/soulseek/network")
        .authorization_bearer(token)
        .await
}

async fn status_ok(env: &Env) -> Value {
    let res = status(env, &env.admin).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    res.json()
}

async fn command(env: &Env, token: &str, which: &str, body: Value) -> axum_test::TestResponse {
    env.server
        .post(&format!("/api/soulseek/network/{which}"))
        .authorization_bearer(token)
        .json(&body)
        .await
}

/// A token for a new `kind` profile of the admin.
fn sibling(env: &Env, profile: aether_core::profile::ProfileId) -> String {
    env.state.jwt.issue_access(
        env.user.account(),
        profile,
        &env.user.username,
        &env.user.role,
        env.user.token_version,
    )
}

async fn sibling_token(env: &Env, kind: ProfileKind) -> String {
    let profile = profiles::create(
        &env.state.pool,
        env.user.account(),
        NewProfile {
            name: format!("{kind:?}"),
            kind,
            avatar: None,
        },
    )
    .await
    .unwrap()
    .unwrap();
    sibling(env, profile.id)
}

async fn settings_rows(pool: &PgPool) -> Vec<(String, Option<Value>, Option<Vec<u8>>)> {
    sqlx::query_as("SELECT key, value, secret_enc FROM settings_kv ORDER BY key")
        .fetch_all(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_admins_main_profile_reads_or_commands_the_network(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    let generation = status_ok(&env).await["generation"].clone();
    s.seen.lock().unwrap().clear();
    let standard = sibling_token(&env, ProfileKind::Standard).await;
    let kids = sibling_token(&env, ProfileKind::Kids).await;
    for token in [&env.member, &standard, &kids] {
        assert_eq!(
            status(&env, token).await.status_code(),
            StatusCode::FORBIDDEN
        );
        for which in ["connect", "disconnect"] {
            let res = command(&env, token, which, json!({ "generation": generation })).await;
            assert_eq!(res.status_code(), StatusCode::FORBIDDEN, "{which}");
        }
    }
    let anonymous = env.server.get("/api/soulseek/network").await;
    assert_eq!(anonymous.status_code(), StatusCode::UNAUTHORIZED);
    assert!(s.seen().is_empty(), "{:?}", s.seen());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn unconfigured_or_switched_off_contacts_nothing(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    let body = status_ok(&env).await;
    assert_eq!(body["configured"], false);
    assert_eq!(body["state"], Value::Null);
    let generation = body["generation"].clone();
    for settings in [
        json!({ "soulseekEnabled": false, "slskdUrl": s.url(), "slskdApiKey": "k" }),
        json!({ "soulseekEnabled": true, "slskdUrl": null }),
    ] {
        save(&env, settings).await;
        let body = status_ok(&env).await;
        assert_eq!(body["configured"], false, "{body}");
        let res = command(
            &env,
            &env.admin,
            "connect",
            json!({ "generation": body["generation"] }),
        )
        .await;
        assert_eq!(res.status_code(), StatusCode::CONFLICT, "{}", res.text());
        assert_eq!(res.json::<Value>()["code"], "notConfigured");
    }
    let _ = generation;
    assert!(s.seen().is_empty(), "{:?}", s.seen());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn saving_settings_never_connects(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    save(&env, json!({ "soulseekEnabled": true })).await;
    assert!(
        s.seen().is_empty(),
        "a save contacted slskd: {:?}",
        s.seen()
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn status_is_sanitized_and_names_only_the_logged_in_account(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    s.set_state(
        200,
        app_state("Connected, LoggedIn", Some("my-soulseek"), false),
    );
    let body = status_ok(&env).await;
    assert_eq!(body["configured"], true);
    assert_eq!(body["reachable"], true);
    assert_eq!(body["problem"], Value::Null);
    assert_eq!(body["state"], "loggedIn");
    assert_eq!(body["username"], "my-soulseek");
    assert_eq!(body["searchReady"], true);
    assert!(body["generation"].is_i64(), "{body}");
    let text = body.to_string();
    for secret in ["adm-key", "127.0.0.1", "slsknet", &s.port.to_string()] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
    let seen = s.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        (seen[0].method.as_str(), seen[0].target.as_str()),
        ("GET", "/api/v0/application")
    );
    assert_eq!(seen[0].api_key.as_deref(), Some("adm-key"));

    s.set_state(200, app_state("Disconnected", Some("my-soulseek"), true));
    let body = status_ok(&env).await;
    assert_eq!(body["state"], "disconnected");
    assert_eq!(body["username"], Value::Null);
    assert_eq!(body["retrying"], true);
    assert_eq!(body["searchReady"], false);

    // Connected to the server but not logged in: not ready, no account named.
    s.set_state(200, app_state("Connected", Some("my-soulseek"), false));
    let body = status_ok(&env).await;
    assert_eq!(body["state"], "connected");
    assert_eq!(body["username"], Value::Null);
    assert_eq!(body["searchReady"], false);

    s.set_state(401, json!({}));
    let body = status_ok(&env).await;
    assert_eq!(body["reachable"], false);
    assert_eq!(body["problem"], "keyRejected");
    assert_eq!(body["state"], Value::Null);
    assert_eq!(body["searchReady"], false);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn connect_and_disconnect_send_one_request_each_with_the_stored_pair(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    let generation = status_ok(&env).await["generation"].clone();
    s.seen.lock().unwrap().clear();
    for (which, code, method, result) in [
        ("connect", 200, "PUT", "accepted"),
        ("connect", 205, "PUT", "restarted"),
        ("disconnect", 204, "DELETE", "accepted"),
    ] {
        s.set_command(code);
        let res = command(&env, &env.admin, which, json!({ "generation": generation })).await;
        assert_eq!(res.status_code(), StatusCode::OK, "{which}: {}", res.text());
        assert_eq!(res.json::<Value>()["result"], result);
        let seen = s.seen();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].method, method);
        assert_eq!(seen[0].target, "/api/v0/server");
        assert_eq!(seen[0].api_key.as_deref(), Some("adm-key"));
        s.seen.lock().unwrap().clear();
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn refusals_are_reported_with_fixed_codes(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("rw-key")).await;
    let generation = status_ok(&env).await["generation"].clone();
    for (code, want) in [
        (403, "adminKeyRequired"),
        (401, "keyRejected"),
        (500, "unexpected"),
    ] {
        s.set_command(code);
        let res = command(
            &env,
            &env.admin,
            "connect",
            json!({ "generation": generation }),
        )
        .await;
        assert_eq!(res.status_code(), StatusCode::BAD_GATEWAY, "{}", res.text());
        let body: Value = res.json();
        assert_eq!(body["code"], want);
        assert!(body["error"].is_string());
        assert!(!res.text().contains("rw-key"));
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_stale_generation_sends_nothing_and_a_new_origin_never_gets_the_old_key(pool: PgPool) {
    let a = stub().await;
    let b = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &a.url(), Some("key-for-a")).await;
    let old = status_ok(&env).await["generation"].clone();
    // The address changes without a fresh key: the old key is dropped (D-291).
    configure(&env, &b.url(), None).await;
    a.seen.lock().unwrap().clear();
    for which in ["connect", "disconnect"] {
        let res = command(&env, &env.admin, which, json!({ "generation": old })).await;
        assert_eq!(res.status_code(), StatusCode::CONFLICT, "{}", res.text());
        let body: Value = res.json();
        assert_eq!(body["code"], "staleSettings");
        assert_ne!(body["generation"], old);
    }
    assert!(a.seen().is_empty() && b.seen().is_empty());
    let fresh = status_ok(&env).await["generation"].clone();
    b.seen.lock().unwrap().clear();
    let res = command(&env, &env.admin, "connect", json!({ "generation": fresh })).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let seen = b.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0].api_key, None,
        "the old key followed the new address"
    );
    assert!(a.seen().is_empty());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_body_without_a_generation_is_refused_before_sending(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, true).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    s.seen.lock().unwrap().clear();
    for body in [
        json!({}),
        json!({ "generation": "1" }),
        json!([1]),
        json!({ "generation": null }),
    ] {
        let res = command(&env, &env.admin, "connect", body.clone()).await;
        assert_eq!(res.status_code(), StatusCode::BAD_REQUEST, "{body}");
    }
    assert!(s.seen().is_empty());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_lost_answer_is_unknown_sent_once_and_changes_no_settings(pool: PgPool) {
    // Accepts connections and never answers.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let accepted = Arc::new(Mutex::new(0usize));
    let count = accepted.clone();
    let held = tokio::spawn(async move {
        let mut sockets = Vec::new();
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            *count.lock().unwrap() += 1;
            sockets.push(socket);
        }
    });
    let env = setup(pool.clone(), true).await;
    configure(&env, &format!("http://127.0.0.1:{port}"), Some("adm-key")).await;
    let generation: i64 = sqlx::query_scalar(
        "SELECT coalesce((SELECT (value #>> '{}')::bigint FROM settings_kv WHERE key = 'slskdGeneration'), 0)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let before = settings_rows(&pool).await;
    let started = std::time::Instant::now();
    let res = command(
        &env,
        &env.admin,
        "connect",
        json!({ "generation": generation }),
    )
    .await;
    assert_eq!(
        res.status_code(),
        StatusCode::GATEWAY_TIMEOUT,
        "{}",
        res.text()
    );
    assert_eq!(res.json::<Value>()["code"], "unknownOutcome");
    assert!(started.elapsed() < Duration::from_secs(30));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(*accepted.lock().unwrap(), 1, "the command was repeated");
    assert_eq!(settings_rows(&pool).await, before, "settings changed");
    held.abort();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn without_outbound_access_nothing_is_sent(pool: PgPool) {
    let s = stub().await;
    let env = setup(pool, false).await;
    configure(&env, &s.url(), Some("adm-key")).await;
    let body = status_ok(&env).await;
    assert_eq!(body["configured"], true);
    assert_eq!(body["problem"], "outboundOff");
    let res = command(
        &env,
        &env.admin,
        "connect",
        json!({ "generation": body["generation"] }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::CONFLICT);
    assert_eq!(res.json::<Value>()["code"], "outboundOff");
    assert!(s.seen().is_empty());
}
