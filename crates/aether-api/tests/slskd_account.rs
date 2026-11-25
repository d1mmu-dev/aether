//! M7 (D-307): the Soulseek network account of the Aether-managed local slskd. The engine is a
//! local stand-in on an ephemeral loopback port that records every request and, like slskd with
//! its config watch on, answers `GET /api/v0/options` from the managed file it reads at that
//! moment (redacted). The managed file lives in a test-owned 0700 temporary folder. Pinned
//! contract: slskd 0.26.2 `GET /api/v0/options` and `GET /api/v0/options/startup`
//! (Administrator), `GET /api/v0/application`.

mod common;

use std::collections::VecDeque;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_api::AppState;
use aether_core::config::SlskdManaged;
use aether_core::identify::IdentifySwitch;
use aether_core::profile::ProfileKind;
use aether_db::PgPool;
use aether_db::profiles::{self, NewProfile};
use aether_net::{Bases, Net, NetConfig};
use axum::Json;
use axum::Router;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum_test::TestServer;
use serde_json::{Value, json};

/// Every request seen: method, path, API key.
type Log = Arc<Mutex<Vec<(String, String, Option<String>)>>>;
/// Something to do on the n-th `/application` call.
type OnCall<T> = Arc<Mutex<Option<(usize, T)>>>;

const KEY: &str = "aether-admin-key-0123456789";
const CANARY: &str = "canary-soulseek-pass-4711";

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_managed_engine_without_an_account_never_starts_connecting(pool: PgPool) {
    let env = setup(pool, true).await;
    let mut doc = fixture();
    let fields = doc["soulseek"].as_object_mut().unwrap();
    fields.remove("username");
    fields.remove("password");
    write_file(&env.file, &serde_json::to_vec_pretty(&doc).unwrap(), 0o600);
    let generation = account_ok(&env).await["generation"].clone();
    env.engine.clear();
    let res = env
        .server
        .post("/api/soulseek/network/connect")
        .authorization_bearer(&env.admin)
        .json(&json!({"generation": generation}))
        .await;
    assert_eq!(res.status_code(), StatusCode::CONFLICT, "{}", res.text());
    assert_eq!(res.json::<Value>()["code"], "accountRequired");
    assert!(
        env.engine.seen().is_empty(),
        "an empty account sent a network command"
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_first_account_save_accepts_omitted_null_engine_options(pool: PgPool) {
    let env = setup(pool, true).await;
    let mut doc = fixture();
    let fields = doc["soulseek"].as_object_mut().unwrap();
    fields.remove("username");
    fields.remove("password");
    write_file(&env.file, &serde_json::to_vec_pretty(&doc).unwrap(), 0o600);
    env.engine.set_states(vec![state("None", false, false)]);
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let saved = file_doc(&env);
    assert_eq!(saved["soulseek"]["username"], "new-user");
    assert_eq!(saved["soulseek"]["password"], CANARY);
    assert!(
        env.engine
            .seen()
            .iter()
            .all(|(method, _, _)| method == "GET")
    );
}

fn fixture() -> Value {
    json!({
        "debug": false,
        "remote_configuration": false,
        "flags": { "no_connect": true, "no_share_scan": true },
        "shares": { "directories": [] },
        "web": { "authentication": { "username": "web-admin", "password": "web-secret",
            "api_keys": { "aether": { "key": KEY, "role": "administrator" } } } },
        "soulseek": { "address": "vps.slsknet.org", "port": 2271, "listen_port": 50300,
            "username": "old-user", "password": "old-pass" },
        "unknown_future": { "x": [1, 2, 3] }
    })
}

fn idle_state() -> Value {
    state("Disconnected", false, false)
}

fn state(flags: &str, watchdog: bool, attempting: bool) -> Value {
    let has = |f: &str| flags.split(", ").any(|x| x == f);
    json!({
        "pendingReconnect": false,
        "server": { "address": "vps.slsknet.org:2271", "state": flags,
            "isConnected": has("Connected"), "isConnecting": has("Connecting"),
            "isLoggedIn": has("LoggedIn"), "isLoggingIn": has("LoggingIn"),
            "isTransitioning": has("Connecting") || has("Disconnecting") || has("LoggingIn") },
        "connectionWatchdog": { "isEnabled": watchdog, "isAttemptingConnection": attempting,
            "isAwaitingVpn": false, "nextAttemptAt": null },
        "user": { "username": null }
    })
}

/// The engine stand-in.
#[derive(Clone)]
struct Engine {
    seen: Log,
    file: PathBuf,
    port: u16,
    options_code: Arc<Mutex<u16>>,
    debug: Arc<AtomicBool>,
    /// `debug` as the engine started with it (slskd sets its log level once, at start).
    startup_debug: Arc<AtomicBool>,
    startup_code: Arc<Mutex<u16>>,
    /// The effective `flags.noConnect`.
    no_connect: Arc<AtomicBool>,
    no_watch: Arc<AtomicBool>,
    /// Config watch: answer from the file as it is now; otherwise from the first read.
    reload: Arc<AtomicBool>,
    frozen: Arc<Mutex<Option<(Value, Value)>>>,
    /// A command-line username that wins over the file.
    cli_username: Arc<Mutex<Option<String>>>,
    /// `/application` answers in order; the last one repeats.
    states: Arc<Mutex<VecDeque<Value>>>,
    application_calls: Arc<Mutex<usize>>,
    /// On the n-th `/application` call: overwrite the file in place with these bytes.
    edit_on_call: OnCall<Vec<u8>>,
    /// On the n-th `/application` call: start overriding the username.
    cli_on_call: OnCall<String>,
}

impl Engine {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn seen(&self) -> Vec<(String, String, Option<String>)> {
        self.seen.lock().unwrap().clone()
    }
    fn clear(&self) {
        self.seen.lock().unwrap().clear();
        *self.application_calls.lock().unwrap() = 0;
    }
    fn set_states(&self, states: Vec<Value>) {
        *self.states.lock().unwrap() = states.into();
        *self.application_calls.lock().unwrap() = 0;
    }

    fn startup(&self) -> Response {
        let code = *self.startup_code.lock().unwrap();
        if code != 200 {
            return StatusCode::from_u16(code).unwrap().into_response();
        }
        Json(json!({
            "debug": self.startup_debug.load(Ordering::SeqCst),
            "remoteConfiguration": false,
            "flags": { "noConnect": true, "noConfigWatch": false },
            "soulseek": { "address": "vps.slsknet.org", "username": "old-user", "password": "*****" },
            "web": { "authentication": { "apiKeys": { "aether": { "key": "*****" } } } }
        }))
        .into_response()
    }

    fn options(&self) -> Response {
        let code = *self.options_code.lock().unwrap();
        if code != 200 {
            return StatusCode::from_u16(code).unwrap().into_response();
        }
        let doc: Value =
            serde_json::from_slice(&fs::read(&self.file).unwrap()).unwrap_or(json!({}));
        let now = (
            doc["soulseek"]["username"].clone(),
            doc["soulseek"]["password"].clone(),
        );
        let (username, password) = if self.reload.load(Ordering::SeqCst) {
            now
        } else {
            self.frozen.lock().unwrap().get_or_insert(now).clone()
        };
        let username = self
            .cli_username
            .lock()
            .unwrap()
            .clone()
            .map_or(username, Value::String);
        let password = if password.is_string() {
            json!("*****")
        } else {
            Value::Null
        };
        let mut body = json!({
            "debug": self.debug.load(Ordering::SeqCst),
            "remoteConfiguration": false,
            "flags": { "noConnect": self.no_connect.load(Ordering::SeqCst),
                "noConfigWatch": self.no_watch.load(Ordering::SeqCst) },
            "soulseek": { "address": "vps.slsknet.org", "username": username, "password": password },
            "web": { "authentication": { "apiKeys": { "aether": { "key": "*****" } } } }
        });
        // slskd's real serializer omits null optional fields on first setup.
        body["soulseek"]
            .as_object_mut()
            .unwrap()
            .retain(|_, v| !v.is_null());
        Json(body).into_response()
    }

    fn application(&self) -> Response {
        let n = {
            let mut calls = self.application_calls.lock().unwrap();
            *calls += 1;
            *calls
        };
        if let Some((at, bytes)) = self.edit_on_call.lock().unwrap().clone()
            && at == n
        {
            fs::write(&self.file, bytes).unwrap();
        }
        if let Some((at, name)) = self.cli_on_call.lock().unwrap().clone()
            && at == n
        {
            *self.cli_username.lock().unwrap() = Some(name);
        }
        let mut states = self.states.lock().unwrap();
        let body = if states.len() > 1 {
            states.pop_front().unwrap()
        } else {
            states.front().cloned().unwrap_or_else(idle_state)
        };
        Json(body).into_response()
    }
}

async fn engine(file: PathBuf) -> Engine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let e = Engine {
        seen: Arc::default(),
        file,
        port,
        options_code: Arc::new(Mutex::new(200)),
        debug: Arc::default(),
        startup_debug: Arc::default(),
        startup_code: Arc::new(Mutex::new(200)),
        no_connect: Arc::new(AtomicBool::new(true)),
        no_watch: Arc::default(),
        reload: Arc::new(AtomicBool::new(true)),
        frozen: Arc::default(),
        cli_username: Arc::default(),
        states: Arc::new(Mutex::new(VecDeque::from([idle_state()]))),
        application_calls: Arc::default(),
        edit_on_call: Arc::default(),
        cli_on_call: Arc::default(),
    };
    let me = e.clone();
    let app = Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
        let me = me.clone();
        async move {
            let key = headers
                .get("x-api-key")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            me.seen
                .lock()
                .unwrap()
                .push((method.to_string(), uri.path().to_string(), key));
            match (method, uri.path()) {
                (Method::GET, "/api/v0/options") => me.options(),
                (Method::GET, "/api/v0/options/startup") => me.startup(),
                (Method::GET, "/api/v0/application") => me.application(),
                (_, "/api/v0/server") => StatusCode::OK.into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    e
}

struct Env {
    server: TestServer,
    state: AppState,
    admin: String,
    member: String,
    user: aether_db::users::User,
    engine: Engine,
    file: PathBuf,
    dir: PathBuf,
    _tmp: tempfile::TempDir,
}

fn write_file(path: &PathBuf, bytes: &[u8], mode: u32) {
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
}

/// A managed deployment pinned to the engine's origin, with the engine stored as the slskd.
/// Every log line of this test binary (all tests use the canary password), at TRACE level. A
/// global subscriber, so events on any runtime thread are captured.
#[derive(Clone, Default)]
struct Buf(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Buf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn capture_logs() -> Buf {
    static LOGS: std::sync::OnceLock<Buf> = std::sync::OnceLock::new();
    LOGS.get_or_init(|| {
        let buf = Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || writer.clone())
            .finish();
        tracing::subscriber::set_global_default(subscriber).expect("one global subscriber");
        buf
    })
    .clone()
}

async fn setup(pool: PgPool, managed: bool) -> Env {
    capture_logs();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("app");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join("slskd.yml");
    write_file(
        &file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );
    let engine = engine(file.clone()).await;
    let net = Arc::new(Net::new(
        NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
        pool.clone(),
        IdentifySwitch::new(false, true),
    ));
    let state = common::state(pool)
        .with_net(net)
        .with_account_readback(Duration::from_millis(600))
        .with_slskd_managed(managed.then(|| SlskdManaged {
            config_file: file.clone(),
            origin: engine.url(),
        }));
    let (user, admin) = common::user_with_token(&state, "ana").await;
    let (_, member) = common::user_with_token(&state, "ben").await;
    let server = TestServer::new(aether_api::router(state.clone())).unwrap();
    let env = Env {
        server,
        state,
        admin,
        member,
        user,
        engine,
        file,
        dir,
        _tmp: tmp,
    };
    configure(&env, &env.engine.url(), Some(KEY)).await;
    env
}

async fn configure(env: &Env, url: &str, key: Option<&str>) {
    let mut body = json!({ "soulseekEnabled": true, "slskdUrl": url });
    if let Some(key) = key {
        body["slskdApiKey"] = json!(key);
    }
    let res = env
        .server
        .post("/api/system-settings")
        .authorization_bearer(&env.admin)
        .json(&body)
        .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
}

async fn account(env: &Env, token: &str) -> axum_test::TestResponse {
    env.server
        .get("/api/soulseek/account")
        .authorization_bearer(token)
        .await
}

async fn account_ok(env: &Env) -> Value {
    let res = account(env, &env.admin).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    res.json()
}

async fn save(env: &Env, body: Value) -> axum_test::TestResponse {
    env.server
        .post("/api/soulseek/account")
        .authorization_bearer(&env.admin)
        .json(&body)
        .await
}

async fn save_new(env: &Env) -> axum_test::TestResponse {
    let generation = account_ok(env).await["generation"].clone();
    env.engine.clear();
    save(
        env,
        json!({ "generation": generation, "username": "new-user", "password": CANARY }),
    )
    .await
}

fn file_doc(env: &Env) -> Value {
    serde_json::from_slice(&fs::read(&env.file).unwrap()).unwrap()
}

/// The managed file is byte-for-byte the fixture and nothing else was created next to it.
fn untouched(env: &Env) {
    assert_eq!(
        fs::read(&env.file).unwrap(),
        serde_json::to_vec_pretty(&fixture()).unwrap()
    );
    let names: Vec<String> = fs::read_dir(&env.dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["slskd.yml"], "nothing written beside the file");
}

fn code(res: &axum_test::TestResponse) -> String {
    res.json::<Value>()["code"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// Only reads were sent: `GET /options[/startup]` and `GET /application`, never a command or a
/// config write.
fn only_reads(env: &Env) {
    for (method, path, key) in env.engine.seen() {
        assert_eq!(method, "GET", "{path}");
        assert!(
            path == "/api/v0/options"
                || path == "/api/v0/options/startup"
                || path == "/api/v0/application",
            "{method} {path}"
        );
        assert_eq!(key.as_deref(), Some(KEY));
    }
}

fn no_secret(env: &Env, text: &str) {
    for secret in [
        CANARY,
        "old-pass",
        "web-secret",
        KEY,
        env.file.to_str().unwrap(),
        "slskd.yml",
        &env.engine.port.to_string(),
    ] {
        assert!(!text.contains(secret), "{secret} leaked: {text}");
    }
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
    env.state.jwt.issue_access(
        env.user.account(),
        profile.id,
        &env.user.username,
        &env.user.role,
        env.user.token_version,
    )
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_admins_main_profile_reads_or_saves_the_account(pool: PgPool) {
    let env = setup(pool, true).await;
    let generation = account_ok(&env).await["generation"].clone();
    env.engine.clear();
    let standard = sibling_token(&env, ProfileKind::Standard).await;
    let kids = sibling_token(&env, ProfileKind::Kids).await;
    for token in [&env.member, &standard, &kids] {
        let res = account(&env, token).await;
        assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
        assert!(!res.text().contains("old-user"));
        let res = env
            .server
            .post("/api/soulseek/account")
            .authorization_bearer(token)
            .json(&json!({ "generation": generation, "username": "x", "password": CANARY }))
            .await;
        assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
    }
    let anonymous = env.server.get("/api/soulseek/account").await;
    assert_eq!(anonymous.status_code(), StatusCode::UNAUTHORIZED);
    assert!(env.engine.seen().is_empty());
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn without_a_managed_deployment_every_engine_is_external_and_read_only(pool: PgPool) {
    let env = setup(pool, false).await;
    let body = account_ok(&env).await;
    assert_eq!(body["mode"], "external");
    assert_eq!(body["editable"], false);
    assert_eq!(body["reason"], "notManaged");
    assert_eq!(body["username"], Value::Null);
    env.engine.clear();
    let res = save(
        &env,
        json!({ "generation": body["generation"], "username": "new-user", "password": CANARY }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::CONFLICT, "{}", res.text());
    assert_eq!(code(&res), "notManaged");
    assert!(env.engine.seen().is_empty());
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_managed_account_shows_its_username_and_never_a_secret(pool: PgPool) {
    let env = setup(pool, true).await;
    env.engine.clear();
    let res = account(&env, &env.admin).await;
    assert_eq!(res.status_code(), StatusCode::OK);
    let body: Value = res.json();
    assert_eq!(body["mode"], "managed");
    assert_eq!(body["editable"], true);
    assert_eq!(body["reason"], Value::Null);
    assert_eq!(body["username"], "old-user");
    assert_eq!(body["hasPassword"], true);
    assert!(body["generation"].is_i64());
    no_secret(&env, &res.text());
    assert!(
        env.engine.seen().is_empty(),
        "reading the account contacts nothing"
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_save_writes_only_the_account_reads_it_back_and_never_connects(pool: PgPool) {
    let env = setup(pool, true).await;
    let settings_before: Vec<(String, Option<Value>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT key, value, secret_enc FROM settings_kv ORDER BY key")
            .fetch_all(&env.state.pool)
            .await
            .unwrap();
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["applied"], "passwordUnverified");
    assert_eq!(body["reloadSeen"], true);
    assert_eq!(body["durable"], true);
    assert_eq!(body["engineBusyAfterSave"], false);
    no_secret(&env, &res.text());
    only_reads(&env);
    assert!(
        env.engine
            .seen()
            .iter()
            .any(|(_, p, _)| p == "/api/v0/options"),
        "the effective options were checked"
    );

    let mut want = fixture();
    want["soulseek"]["username"] = json!("new-user");
    want["soulseek"]["password"] = json!(CANARY);
    assert_eq!(file_doc(&env), want);
    let backup = env.dir.join("slskd.yml.aether-prev");
    assert_eq!(
        fs::read(&backup).unwrap(),
        serde_json::to_vec_pretty(&fixture()).unwrap()
    );
    assert_eq!(
        fs::metadata(&backup).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert_eq!(
        fs::metadata(&env.file).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Aether stores nothing: the engine's file is the only copy of the password.
    let settings_after: Vec<(String, Option<Value>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT key, value, secret_enc FROM settings_kv ORDER BY key")
            .fetch_all(&env.state.pool)
            .await
            .unwrap();
    assert_eq!(settings_before, settings_after);

    let body = account_ok(&env).await;
    assert_eq!(body["username"], "new-user");
    assert_eq!(body["hasPassword"], true);

    // A password-only change cannot be seen through the redacted options (same username, the
    // password still `*****`): the reload is unknown, and said so.
    let res = save(
        &env,
        json!({ "generation": body["generation"], "username": "new-user", "password": "third-pass" }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["applied"], "reloadUnknown");
    assert_eq!(body["reloadSeen"], false);
    assert_eq!(file_doc(&env)["soulseek"]["password"], "third-pass");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_password_only_change_is_never_reported_as_loaded(pool: PgPool) {
    let env = setup(pool, true).await;
    // An engine that never reloads (a single-file bind mount, a slow or missing watch) answers
    // exactly like one that did: same username, password `*****`.
    env.engine.reload.store(false, Ordering::SeqCst);
    let generation = account_ok(&env).await["generation"].clone();
    env.engine.clear();
    let res = save(
        &env,
        json!({ "generation": generation, "username": "old-user", "password": CANARY }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["applied"], "reloadUnknown");
    assert_eq!(body["reloadSeen"], false);
    assert_eq!(file_doc(&env)["soulseek"]["password"], CANARY);
    no_secret(&env, &res.text());
    only_reads(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_real_engine_that_never_connected_accepts_the_account(pool: PgPool) {
    let env = setup(pool, true).await;
    // slskd 0.26.2 with `no_connect` reports the empty flag set until the first Connect.
    env.engine.set_states(vec![state("None", false, false)]);
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["applied"], "passwordUnverified");
    assert_eq!(body["engineBusyAfterSave"], false);
    assert_eq!(file_doc(&env)["soulseek"]["username"], "new-user");
    only_reads(&env);
    // `None` with its watchdog on is not idle.
    write_file(
        &env.file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );
    env.engine.set_states(vec![state("None", true, false)]);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "engineBusy".into())
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn debug_at_startup_is_refused_before_the_password_is_written(pool: PgPool) {
    let env = setup(pool, true).await;
    // slskd sets its log level once, at start: a later `debug: false` does not stop it logging
    // the changed password at debug level.
    env.engine.startup_debug.store(true, Ordering::SeqCst);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "debugAtStartup".into())
    );
    no_secret(&env, &res.text());
    assert!(
        env.engine
            .seen()
            .iter()
            .any(|(_, p, _)| p == "/api/v0/options/startup")
    );
    only_reads(&env);
    untouched(&env);
    env.engine.startup_debug.store(false, Ordering::SeqCst);
    for (status, want) in [
        (403, "adminKeyRequired"),
        (401, "keyRejected"),
        (500, "unexpected"),
    ] {
        *env.engine.startup_code.lock().unwrap() = status;
        let res = save_new(&env).await;
        assert_eq!(res.status_code(), StatusCode::BAD_GATEWAY, "{status}");
        assert_eq!(code(&res), want);
        only_reads(&env);
        untouched(&env);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn no_connect_must_be_on_in_the_file_and_in_effect(pool: PgPool) {
    let env = setup(pool, true).await;
    let generation = account_ok(&env).await["generation"].clone();
    // In the file: missing or not exactly true. Read-only, refused, nothing contacted or written.
    let mut missing = fixture();
    missing["flags"]
        .as_object_mut()
        .unwrap()
        .remove("no_connect");
    let mut off = fixture();
    off["flags"]["no_connect"] = json!(false);
    for doc in [missing, off] {
        let bytes = serde_json::to_vec_pretty(&doc).unwrap();
        write_file(&env.file, &bytes, 0o600);
        let body = account_ok(&env).await;
        assert_eq!(body["editable"], false, "{doc}");
        assert_eq!(body["reason"], "autoConnect");
        env.engine.clear();
        let res = save(
            &env,
            json!({ "generation": generation, "username": "new-user", "password": CANARY }),
        )
        .await;
        assert_eq!(
            (res.status_code(), code(&res)),
            (StatusCode::CONFLICT, "autoConnect".into())
        );
        assert!(env.engine.seen().is_empty());
        assert_eq!(fs::read(&env.file).unwrap(), bytes);
    }
    // In effect (another configuration source turns it off): refused before writing.
    write_file(
        &env.file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );
    env.engine.no_connect.store(false, Ordering::SeqCst);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "autoConnect".into())
    );
    only_reads(&env);
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_busy_engine_answers_the_same_for_a_right_or_wrong_password_guess(pool: PgPool) {
    let env = setup(pool, true).await;
    env.engine
        .set_states(vec![state("Connected, LoggedIn", false, false)]);
    let generation = account_ok(&env).await["generation"].clone();
    for body in [
        json!({ "generation": generation, "username": "old-user", "password": "old-pass" }),
        json!({ "generation": generation, "username": "old-user", "password": "wrong-guess" }),
        json!({ "generation": generation, "username": "old-user" }),
    ] {
        env.engine.clear();
        let res = save(&env, body.clone()).await;
        assert_eq!(
            (res.status_code(), code(&res)),
            (StatusCode::CONFLICT, "engineBusy".into()),
            "{body}"
        );
        only_reads(&env);
        untouched(&env);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_busy_engine_is_never_written(pool: PgPool) {
    let env = setup(pool, true).await;
    for busy in [
        state("Connected, LoggedIn", false, false),
        state("Connected", false, false),
        state("Connecting", true, true),
        state("Connected, LoggingIn", true, true),
        state("Disconnecting", false, false),
        state("Disconnected", true, false),
        state("Disconnected", true, true),
    ] {
        env.engine.set_states(vec![busy.clone()]);
        let res = save_new(&env).await;
        assert_eq!(
            res.status_code(),
            StatusCode::CONFLICT,
            "{busy}: {}",
            res.text()
        );
        assert_eq!(code(&res), "engineBusy", "{busy}");
        only_reads(&env);
        untouched(&env);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn effective_options_that_make_a_save_unsafe_are_refused_before_writing(pool: PgPool) {
    let env = setup(pool, true).await;
    env.engine.debug.store(true, Ordering::SeqCst);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "debugOn".into())
    );
    env.engine.debug.store(false, Ordering::SeqCst);
    env.engine.no_watch.store(true, Ordering::SeqCst);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "configWatchOff".into())
    );
    env.engine.no_watch.store(false, Ordering::SeqCst);
    for (status, want) in [
        (403, "adminKeyRequired"),
        (401, "keyRejected"),
        (500, "unexpected"),
    ] {
        *env.engine.options_code.lock().unwrap() = status;
        let res = save_new(&env).await;
        assert_eq!(res.status_code(), StatusCode::BAD_GATEWAY, "{status}");
        assert_eq!(code(&res), want);
    }
    *env.engine.options_code.lock().unwrap() = 200;
    // Another configuration source (a command-line argument) wins over the file.
    *env.engine.cli_username.lock().unwrap() = Some("cli-user".into());
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "overridden".into())
    );
    only_reads(&env);
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_file_must_hold_the_stored_key_and_the_origin_must_be_the_pinned_one(pool: PgPool) {
    let env = setup(pool, true).await;
    configure(&env, &env.engine.url(), Some("some-other-key-0123456789")).await;
    let body = account_ok(&env).await;
    assert_eq!(body["mode"], "managed");
    assert_eq!(body["editable"], false);
    assert_eq!(body["reason"], "keyNotInFile");
    assert_eq!(body["username"], Value::Null);
    env.engine.clear();
    let res = save(
        &env,
        json!({ "generation": body["generation"], "username": "new-user", "password": CANARY }),
    )
    .await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "keyNotInFile".into())
    );
    assert!(env.engine.seen().is_empty());

    // The same key on another origin never enables local writes.
    let other_file = env.dir.parent().unwrap().join("other.yml");
    write_file(&other_file, b"{}", 0o600);
    let remote = engine(other_file).await;
    configure(&env, &remote.url(), Some(KEY)).await;
    let body = account_ok(&env).await;
    assert_eq!(body["mode"], "external");
    assert_eq!(body["editable"], false);
    assert_eq!(body["reason"], "originNotManaged");
    assert_eq!(body["username"], Value::Null);
    env.engine.clear();
    let res = save(
        &env,
        json!({ "generation": body["generation"], "username": "new-user", "password": CANARY }),
    )
    .await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "originNotManaged".into())
    );
    assert!(env.engine.seen().is_empty() && remote.seen().is_empty());
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_stale_generation_or_an_unsafe_file_writes_nothing(pool: PgPool) {
    let env = setup(pool, true).await;
    let generation = account_ok(&env).await["generation"].as_i64().unwrap();
    env.engine.clear();
    let res = save(
        &env,
        json!({ "generation": generation - 1, "username": "new-user", "password": CANARY }),
    )
    .await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "staleSettings".into())
    );
    assert!(env.engine.seen().is_empty());
    untouched(&env);

    let original = fs::read(&env.file).unwrap();
    let mut debug = fixture();
    debug["debug"] = json!(true);
    for (bytes, mode, reason) in [
        (serde_json::to_vec_pretty(&debug).unwrap(), 0o600, "debugOn"),
        (original.clone(), 0o644, "fileUnsafe"),
        (b"soulseek:\n  username: me\n".to_vec(), 0o600, "fileFormat"),
    ] {
        write_file(&env.file, &bytes, mode);
        let body = account_ok(&env).await;
        assert_eq!(body["editable"], false, "{reason}");
        assert_eq!(body["reason"], reason);
        env.engine.clear();
        let res = save(
            &env,
            json!({ "generation": generation, "username": "new-user", "password": CANARY }),
        )
        .await;
        assert_eq!(
            (res.status_code(), code(&res)),
            (StatusCode::CONFLICT, reason.into())
        );
        assert!(env.engine.seen().is_empty(), "{reason}");
        assert_eq!(fs::read(&env.file).unwrap(), bytes);
    }
    fs::remove_file(&env.file).unwrap();
    assert_eq!(account_ok(&env).await["reason"], "fileUnavailable");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_new_username_needs_a_fresh_password_and_bodies_are_checked_quietly(pool: PgPool) {
    let env = setup(pool, true).await;
    let generation = account_ok(&env).await["generation"].clone();
    env.engine.clear();
    for body in [
        json!({ "generation": generation, "username": "other-user" }),
        json!({ "generation": generation, "username": "other-user", "password": "" }),
        json!({ "generation": generation, "username": "other-user", "password": null }),
    ] {
        let res = save(&env, body.clone()).await;
        assert_eq!(res.status_code(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code(&res), "passwordRequired");
    }
    for (body, want) in [
        (
            json!({ "generation": generation, "password": CANARY }),
            "invalidBody",
        ),
        (
            json!({ "username": "u", "password": CANARY }),
            "invalidBody",
        ),
        (
            json!({ "generation": "1", "username": "u", "password": CANARY }),
            "invalidBody",
        ),
        (
            json!({ "generation": generation, "username": 5, "password": CANARY }),
            "invalidBody",
        ),
        (
            json!({ "generation": generation, "username": "u", "password": [CANARY] }),
            "invalidBody",
        ),
        (
            json!({ "generation": generation, "username": "u", "password": CANARY, "extra": CANARY }),
            "invalidBody",
        ),
        (json!([generation, "u", CANARY]), "invalidBody"),
        (
            json!({ "generation": generation, "username": " u", "password": CANARY }),
            "invalidUsername",
        ),
        (
            json!({ "generation": generation, "username": "u".repeat(65), "password": CANARY }),
            "invalidUsername",
        ),
        (
            json!({ "generation": generation, "username": "u", "password": format!("{CANARY}\n") }),
            "invalidPassword",
        ),
    ] {
        let res = save(&env, body.clone()).await;
        assert_eq!(res.status_code(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(code(&res), want, "{body}");
        assert!(!res.text().contains(CANARY), "{}", res.text());
    }
    let res = env
        .server
        .post("/api/soulseek/account")
        .authorization_bearer(&env.admin)
        .content_type("application/json")
        .bytes(format!("{{\"password\": \"{CANARY}\"").into())
        .await;
    assert_eq!(res.status_code(), StatusCode::BAD_REQUEST);
    assert!(!res.text().contains(CANARY));
    assert!(
        env.engine.seen().is_empty(),
        "invalid bodies contact nothing"
    );
    // Same username, kept password: nothing to do, after the same engine checks as a change
    // (so the answer never tells a right password guess from a wrong one).
    let res = save(
        &env,
        json!({ "generation": generation, "username": "old-user" }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>()["result"], "unchanged");
    only_reads(&env);
    untouched(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn changes_right_before_the_rename_refuse_and_after_it_are_reported(pool: PgPool) {
    let env = setup(pool, true).await;
    // Busy at the last check before the rename: nothing replaced.
    env.engine
        .set_states(vec![idle_state(), state("Connecting", true, true)]);
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "engineBusy".into())
    );
    assert_eq!(
        fs::read(&env.file).unwrap(),
        serde_json::to_vec_pretty(&fixture()).unwrap()
    );

    // Someone edits the file between the read and the rename: their edit survives.
    let mut edited = fixture();
    edited["shares"]["directories"] = json!(["/music"]);
    let edit = serde_json::to_vec_pretty(&edited).unwrap();
    env.engine.set_states(vec![idle_state()]);
    *env.engine.edit_on_call.lock().unwrap() = Some((2, edit.clone()));
    let res = save_new(&env).await;
    assert_eq!(
        (res.status_code(), code(&res)),
        (StatusCode::CONFLICT, "conflict".into())
    );
    assert_eq!(fs::read(&env.file).unwrap(), edit);
    *env.engine.edit_on_call.lock().unwrap() = None;
    write_file(
        &env.file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );

    // The engine starts connecting right after the rename: saved, and said so.
    env.engine.set_states(vec![
        idle_state(),
        idle_state(),
        state("Connecting", true, true),
    ]);
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["engineBusyAfterSave"], true);
    assert_eq!(file_doc(&env)["soulseek"]["username"], "new-user");
    only_reads(&env);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn readback_tells_an_unloaded_file_from_an_overridden_account(pool: PgPool) {
    let env = setup(pool, true).await;
    // The engine does not reload: the file is committed, but not (yet) in effect.
    env.engine.reload.store(false, Ordering::SeqCst);
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let body: Value = res.json();
    assert_eq!(body["result"], "saved");
    assert_eq!(body["applied"], "savedNotLoaded");
    assert_eq!(file_doc(&env)["soulseek"]["username"], "new-user");

    // Another configuration source takes over after the write: overridden, not loaded.
    write_file(
        &env.file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );
    env.engine.reload.store(true, Ordering::SeqCst);
    *env.engine.cli_on_call.lock().unwrap() = Some((3, "cli-user".into()));
    let res = save_new(&env).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>()["applied"], "overridden");
    only_reads(&env);
}

/// Holds the slskd settings lock on its own connection until `release` is called.
async fn hold_lock(pool: &PgPool) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    let mut conn = pool.acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(7003, hashtext('settings_kv:slskd'))")
        .execute(&mut *conn)
        .await
        .unwrap();
    conn
}

async fn wait_for_lock_waiter(pool: &PgPool) {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
                 AND wait_event_type = 'Lock' AND wait_event = 'advisory'",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting >= 1 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("no request waited for the slskd settings lock");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn account_saves_and_network_commands_wait_for_the_settings_lock(pool: PgPool) {
    let env = setup(pool.clone(), true).await;
    let generation = account_ok(&env).await["generation"].clone();
    env.engine.clear();
    for (path, body) in [
        (
            "/api/soulseek/account",
            json!({ "generation": generation, "username": "new-user", "password": CANARY }),
        ),
        (
            "/api/soulseek/network/connect",
            json!({ "generation": generation }),
        ),
    ] {
        let mut holder = hold_lock(&pool).await;
        let request = env
            .server
            .post(path)
            .authorization_bearer(&env.admin)
            .json(&body);
        let engine = env.engine.clone();
        let release = async {
            wait_for_lock_waiter(&pool).await;
            assert!(
                engine.seen().is_empty(),
                "{path} reached slskd while the lock was held"
            );
            sqlx::query("SELECT pg_advisory_unlock(7003, hashtext('settings_kv:slskd'))")
                .execute(&mut *holder)
                .await
                .unwrap();
        };
        let (res, ()) = tokio::join!(request, release);
        assert_eq!(res.status_code(), StatusCode::OK, "{path}: {}", res.text());
        assert!(!env.engine.seen().is_empty());
        env.engine.clear();
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_password_never_reaches_the_logs(pool: PgPool) {
    let buf = capture_logs();
    let env = setup(pool, true).await;
    assert_eq!(save_new(&env).await.status_code(), StatusCode::OK);
    // Back to the old account, so the next save is a real change that the busy engine refuses.
    write_file(
        &env.file,
        &serde_json::to_vec_pretty(&fixture()).unwrap(),
        0o600,
    );
    env.engine
        .set_states(vec![state("Connected, LoggedIn", false, false)]);
    assert_eq!(save_new(&env).await.status_code(), StatusCode::CONFLICT);
    let generation = account_ok(&env).await["generation"].clone();
    let _ = save(
        &env,
        json!({ "generation": generation, "username": "u", "password": format!("{CANARY}\n") }),
    )
    .await;
    let logs = String::from_utf8_lossy(&buf.0.lock().unwrap()).into_owned();
    assert!(
        logs.contains("managed Soulseek account written"),
        "the capture missed the save"
    );
    assert!(!logs.contains(CANARY), "the password was logged");
    assert!(!logs.contains("old-pass") && !logs.contains("web-secret"));
}
