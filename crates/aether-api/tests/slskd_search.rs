//! M7 Task 2 (D-292): `POST /api/soulseek/search` and `GET /api/soulseek/search/{searchId}`
//! (upstream `routes/soulseek.ts` at kima-hub `b927e30`) over a local stand-in slskd on an
//! ephemeral loopback port that records every request. Nothing reaches a real host
//! (`AETHER_NET_DENY_REAL=1`, `NetConfig::for_tests`).

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_api::AppState;
use aether_core::identify::IdentifySwitch;
use aether_core::profile::ProfileKind;
use aether_db::PgPool;
use aether_db::profiles::{self, NewProfile};
use aether_net::slskd::SearchLimits;
use aether_net::{Bases, Net, NetConfig};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum_test::TestServer;
use serde_json::{Value, json};

const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const KEY: &str = "sk-synthetic-admin";
const NOT_CONFIGURED: &str =
    "Soulseek credentials not configured. Add username/password in System Settings.";

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    api_key: Option<String>,
    body: String,
}

#[derive(Clone)]
struct Stub {
    seen: Arc<Mutex<Vec<Seen>>>,
    port: u16,
}

impl Stub {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

fn json_answer(body: Value) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

/// A stand-in slskd: creates search `ID`, answers `responses`, reports `complete`.
async fn stub(responses: Value, complete: bool) -> Stub {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let log = log.clone();
            let responses = responses.clone();
            async move {
                log.lock().unwrap().push(Seen {
                    method: method.to_string(),
                    target: uri.to_string(),
                    api_key: headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string),
                    body: String::from_utf8_lossy(&body).into_owned(),
                });
                match (method.as_str(), uri.path()) {
                    ("POST", "/api/v0/searches") => json_answer(json!({ "id": ID })),
                    ("GET", p) if p.ends_with("/responses") => json_answer(responses),
                    ("GET", _) => json_answer(json!({ "id": ID, "isComplete": complete })),
                    ("PUT", _) => StatusCode::OK.into_response(),
                    ("DELETE", _) => StatusCode::NO_CONTENT.into_response(),
                    _ => StatusCode::NOT_FOUND.into_response(),
                }
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { seen, port }
}

fn net(pool: &PgPool) -> Arc<Net> {
    Arc::new(Net::new(
        NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
        pool.clone(),
        IdentifySwitch::new(false, true),
    ))
}

fn fast(deadline: Duration) -> SearchLimits {
    SearchLimits {
        deadline,
        request_timeout: Duration::from_millis(500),
        poll_interval: Duration::from_millis(20),
        cleanup_timeout: Duration::from_millis(500),
        ..SearchLimits::default()
    }
}

/// Server, admin token, member token.
async fn setup(pool: PgPool, with_net: bool, limits: SearchLimits) -> (TestServer, String, String) {
    let mut state: AppState = common::state(pool.clone()).with_slskd_search_limits(limits);
    if with_net {
        state = state.with_net(net(&pool));
    }
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let (_, user) = common::user_with_token(&state, "ben").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    (server, admin, user)
}

async fn configure(server: &TestServer, admin: &str, body: Value) {
    let res = server
        .post("/api/system-settings")
        .authorization_bearer(admin)
        .json(&body)
        .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
}

async fn start(server: &TestServer, token: &str, body: Value) -> axum_test::TestResponse {
    server
        .post("/api/soulseek/search")
        .authorization_bearer(token)
        .json(&body)
        .await
}

/// Polls until `complete` (bounded).
async fn results(server: &TestServer, token: &str, id: &str) -> Value {
    for _ in 0..200 {
        let res = server
            .get(&format!("/api/soulseek/search/{id}"))
            .authorization_bearer(token)
            .await;
        assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
        let body: Value = res.json();
        if body["complete"] == json!(true) {
            return body;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("search did not complete");
}

fn sample() -> Value {
    json!([
        {
            "username": "peer-a", "hasFreeUploadSlot": true, "uploadSpeed": 1000, "queueLength": 2,
            "files": [
                { "filename": "Music\\Artist\\Album\\01 - Song.flac", "size": 30000000, "length": 240 },
                { "filename": "Music\\Artist\\Album\\02 - Locked.flac", "size": 1, "isLocked": true }
            ]
        },
        { "username": "peer-b", "files": [ { "filename": "b/x.mp3", "size": 0 } ] }
    ])
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn search_needs_a_signed_in_caller(pool: PgPool) {
    let (server, _, _) = setup(pool, true, fast(Duration::from_secs(1))).await;
    let res = server
        .post("/api/soulseek/search")
        .json(&json!({ "query": "q" }))
        .await;
    assert_eq!(res.status_code(), StatusCode::UNAUTHORIZED);
    let res = server.get(&format!("/api/soulseek/search/{ID}")).await;
    assert_eq!(res.status_code(), StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn search_needs_the_switch_and_a_url(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(1))).await;
    // Off by default, even with a URL.
    configure(&server, &admin, json!({ "slskdUrl": slskd.url() })).await;
    let res = start(&server, &user, json!({ "query": "q" })).await;
    assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(res.json::<Value>()["error"], NOT_CONFIGURED);
    // On, but no URL.
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": "" }),
    )
    .await;
    let res = start(&server, &user, json!({ "query": "q" })).await;
    assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
    assert!(
        slskd.seen().is_empty(),
        "nothing may be sent: {:?}",
        slskd.seen()
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn search_refuses_bad_bodies(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(1))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    for body in [
        json!({}),
        json!({ "artist": "a" }),
        json!({ "title": "t" }),
        json!({ "query": "" }),
        json!({ "query": 5 }),
        json!(["q"]),
    ] {
        let res = start(&server, &user, body.clone()).await;
        assert_eq!(res.status_code(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            res.json::<Value>()["error"],
            "Either 'query' or both 'artist' and 'title' are required"
        );
    }
    let res = start(&server, &user, json!({ "query": "x".repeat(201) })).await;
    assert_eq!(res.status_code(), StatusCode::BAD_REQUEST);
    assert_eq!(res.json::<Value>()["error"], "query is too long");
    assert!(slskd.seen().is_empty());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_member_searches_and_reads_upstream_shaped_results(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(2))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url(), "slskdApiKey": KEY }),
    )
    .await;

    let res = start(
        &server,
        &user,
        json!({ "artist": "Some Artist", "title": "Song" }),
    )
    .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let started: Value = res.json();
    assert_eq!(started["message"], "Search started");
    let id = started["searchId"].as_str().unwrap().to_string();
    assert!(uuid::Uuid::parse_str(&id).is_ok());
    assert!(!res.text().contains(KEY));

    let body = results(&server, &user, &id).await;
    assert_eq!(
        body,
        json!({
            "results": [
                {
                    "username": "peer-a",
                    "path": "Music\\Artist\\Album\\01 - Song.flac",
                    "filename": "01 - Song.flac",
                    "size": 30000000,
                    "bitrate": 1000,
                    "format": "flac",
                    "parsedArtist": "Artist",
                    "parsedAlbum": "Album",
                    "parsedTitle": "Song"
                },
                {
                    "username": "peer-b",
                    "path": "b/x.mp3",
                    "filename": "x.mp3",
                    "size": 0,
                    "bitrate": 0,
                    "format": "mp3",
                    "parsedAlbum": "b",
                    "parsedTitle": "x"
                }
            ],
            "count": 2,
            "complete": true
        })
    );

    // The upstream wire, the admin's key sent only to slskd, and the remote search deleted.
    let mut seen = Vec::new();
    for _ in 0..100 {
        seen = slskd.seen();
        if seen.iter().any(|s| s.method == "DELETE") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let mut post: Value = serde_json::from_str(&seen[0].body).unwrap();
    // The caller-named search (slskd 0.26.2 `SearchRequest.Id`); slskd's answered id is used.
    let sent_id = post["id"].take();
    assert!(uuid::Uuid::parse_str(sent_id.as_str().unwrap()).is_ok());
    assert_eq!(
        post,
        json!({ "id": null, "searchText": "Some Artist Song", "responseLimit": 100 })
    );
    assert!(seen.iter().all(|s| s.api_key.as_deref() == Some(KEY)));
    // Cancelled (slskd `PUT`), then its record deleted: exact id, in that order.
    let exact = format!("/api/v0/searches/{ID}");
    let cleanup: Vec<(&str, &str)> = seen
        .iter()
        .filter(|s| s.method == "PUT" || s.method == "DELETE")
        .map(|s| (s.method.as_str(), s.target.as_str()))
        .collect();
    assert_eq!(
        cleanup,
        [("PUT", exact.as_str()), ("DELETE", exact.as_str())]
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn another_caller_cannot_read_a_search(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(2))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let id = start(&server, &user, json!({ "query": "q" }))
        .await
        .json::<Value>()["searchId"]
        .as_str()
        .unwrap()
        .to_string();
    let missing = json!({ "error": "Search not found or expired", "results": [], "count": 0 });
    for (token, path) in [
        (&admin, format!("/api/soulseek/search/{id}")),
        (&user, format!("/api/soulseek/search/{ID}")),
        (&user, "/api/soulseek/search/not-a-uuid".to_string()),
    ] {
        let res = server.get(&path).authorization_bearer(token).await;
        assert_eq!(res.status_code(), StatusCode::NOT_FOUND, "{path}");
        assert_eq!(res.json::<Value>(), missing);
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_sibling_profile_of_the_same_account_cannot_read_a_search(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let state = common::state(pool.clone())
        .with_slskd_search_limits(fast(Duration::from_secs(2)))
        .with_net(net(&pool));
    let (ana, admin) = common::user_with_token(&state, "ana").await;
    let teen = profiles::create(
        &state.pool,
        ana.account(),
        NewProfile {
            name: "Teen".into(),
            kind: ProfileKind::Standard,
            avatar: None,
        },
    )
    .await
    .unwrap()
    .unwrap();
    let teen_token = common::session_token(&state, &ana, teen.id).await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let id = start(&server, &teen_token, json!({ "query": "q" }))
        .await
        .json::<Value>()["searchId"]
        .as_str()
        .unwrap()
        .to_string();
    let res = server
        .get(&format!("/api/soulseek/search/{id}"))
        .authorization_bearer(&admin)
        .await;
    assert_eq!(res.status_code(), StatusCode::NOT_FOUND);
    let own = results(&server, &teen_token, &id).await;
    assert_eq!(own["count"], 2);
}

/// Security review TM-004: peers' file names are unfiltered, so a Kids profile cannot search.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_kids_profile_cannot_search(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let state = common::state(pool.clone())
        .with_slskd_search_limits(fast(Duration::from_secs(2)))
        .with_net(net(&pool));
    let (ana, admin) = common::user_with_token(&state, "ana").await;
    let kids = profiles::create(
        &state.pool,
        ana.account(),
        NewProfile {
            name: "Kids".into(),
            kind: ProfileKind::Kids,
            avatar: None,
        },
    )
    .await
    .unwrap()
    .unwrap();
    let kids_token = common::session_token(&state, &ana, kids.id).await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let res = start(&server, &kids_token, json!({ "query": "q" })).await;
    assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn searches_beyond_the_limit_are_refused(pool: PgPool) {
    let slskd = stub(json!([]), false).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(3))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    for _ in 0..aether_net::slskd::MAX_SEARCHES {
        let res = start(&server, &user, json!({ "query": "q" })).await;
        assert_eq!(res.status_code(), StatusCode::OK);
    }
    let res = start(&server, &user, json!({ "query": "q" })).await;
    assert_eq!(res.status_code(), StatusCode::TOO_MANY_REQUESTS);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn search_without_an_outbound_client_is_a_conflict(pool: PgPool) {
    let slskd = stub(sample(), true).await;
    let (server, admin, user) = setup(pool, false, fast(Duration::from_secs(1))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let res = start(&server, &user, json!({ "query": "q" })).await;
    assert_eq!(res.status_code(), StatusCode::CONFLICT);
    assert_eq!(
        res.json::<Value>()["error"],
        "Outbound connections are turned off"
    );
    assert!(slskd.seen().is_empty());
}

async fn delete(server: &TestServer, token: &str, id: &str) -> axum_test::TestResponse {
    server
        .delete(&format!("/api/soulseek/search/{id}"))
        .authorization_bearer(token)
        .await
}

/// Project extension (D-304): the page discards a search it no longer shows. Only the owner can,
/// the remote search is stopped and deleted at once, and its concurrency slot is freed.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn deleting_a_search_stops_it_and_frees_its_slot(pool: PgPool) {
    // Never complete on its own within the test.
    let slskd = stub(json!([]), false).await;
    let (server, admin, user) = setup(pool, true, fast(Duration::from_secs(60))).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let mut ids = Vec::new();
    for _ in 0..aether_net::slskd::MAX_SEARCHES {
        let res = start(&server, &user, json!({ "query": "q" })).await;
        assert_eq!(res.status_code(), StatusCode::OK);
        ids.push(
            res.json::<Value>()["searchId"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    assert_eq!(
        start(&server, &user, json!({ "query": "q" }))
            .await
            .status_code(),
        StatusCode::TOO_MANY_REQUESTS
    );
    let missing = json!({ "error": "Search not found or expired", "results": [], "count": 0 });
    // Another profile, an unknown id and a malformed id: not found, nothing stopped.
    for (token, id) in [(&admin, ids[0].as_str()), (&user, ID), (&user, "nope")] {
        let res = delete(&server, token, id).await;
        assert_eq!(res.status_code(), StatusCode::NOT_FOUND, "{id}");
        assert_eq!(res.json::<Value>(), missing);
    }
    let res = server
        .get(&format!("/api/soulseek/search/{}", ids[0]))
        .authorization_bearer(&user)
        .await;
    assert_eq!(res.status_code(), StatusCode::OK);

    let res = delete(&server, &user, &ids[0]).await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>(), json!({ "ok": true }));
    let res = server
        .get(&format!("/api/soulseek/search/{}", ids[0]))
        .authorization_bearer(&user)
        .await;
    assert_eq!(res.status_code(), StatusCode::NOT_FOUND);
    assert_eq!(
        delete(&server, &user, &ids[0]).await.status_code(),
        StatusCode::NOT_FOUND
    );

    // The stopped search is deleted remotely and its slot is free again, long before the deadline.
    let mut started = None;
    for _ in 0..200 {
        let res = start(&server, &user, json!({ "query": "again" })).await;
        if res.status_code() == StatusCode::OK {
            started = Some(res);
            break;
        }
        assert_eq!(res.status_code(), StatusCode::TOO_MANY_REQUESTS);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(started.is_some(), "the deleted search kept its slot");
    let deletes = || {
        slskd
            .seen()
            .into_iter()
            .filter(|s| s.method == "DELETE")
            .count()
    };
    for _ in 0..200 {
        if deletes() > 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // Only the stopped search: every other one is still running (no broad cancel).
    assert_eq!(deletes(), 1, "{:?}", slskd.seen());
    let puts = slskd.seen().iter().filter(|s| s.method == "PUT").count();
    assert_eq!(puts, 1, "{:?}", slskd.seen());
}

/// A stand-in slskd modelled on 0.26.2, keeping the running search task apart from its stored
/// record. POST stores the record and starts a task (under the caller's `id`, else its own) as the
/// request arrives, but answers only once `open` is set. `PUT /searches/{id}` (held until
/// `cancel_open`) answers 404 without a record, else cancels the task and answers 200.
/// `DELETE /searches/{id}` removes ONLY the record (204) or answers 404; a DELETE before that id's
/// successful PUT is counted as premature.
struct Held {
    seen: Arc<Mutex<Vec<Seen>>>,
    records: Ids,
    active: Ids,
    premature: Arc<Mutex<usize>>,
    created: Arc<Mutex<Vec<String>>>,
    open: tokio::sync::watch::Sender<bool>,
    cancel_open: tokio::sync::watch::Sender<bool>,
    port: u16,
}

type Ids = Arc<Mutex<std::collections::HashSet<String>>>;

impl Held {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
    fn count(&self, method: &str) -> usize {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .count()
    }
    fn targets(&self, method: &str) -> Vec<String> {
        let mut out: Vec<String> = self
            .seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .map(|s| s.target.trim_start_matches("/api/v0/searches/").to_string())
            .collect();
        out.sort();
        out
    }
    fn active(&self) -> Vec<String> {
        self.active.lock().unwrap().iter().cloned().collect()
    }
    fn records(&self) -> Vec<String> {
        self.records.lock().unwrap().iter().cloned().collect()
    }
    fn premature(&self) -> usize {
        *self.premature.lock().unwrap()
    }
}

async fn held(creates_open: bool, cancels_open: bool) -> Held {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let (records, active, cancelled): (Ids, Ids, Ids) = Default::default();
    let premature: Arc<Mutex<usize>> = Arc::default();
    let created: Arc<Mutex<Vec<String>>> = Arc::default();
    let (open, gate) = tokio::sync::watch::channel(creates_open);
    let (cancel_open, cancel_gate) = tokio::sync::watch::channel(cancels_open);
    let state = (
        seen.clone(),
        records.clone(),
        active.clone(),
        cancelled,
        premature.clone(),
        created.clone(),
    );
    let app = Router::new().fallback(move |method: Method, uri: Uri, body: Bytes| {
        let (log, records, active, cancelled, premature, made) = state.clone();
        let (mut gate, mut cancel_gate) = (gate.clone(), cancel_gate.clone());
        async move {
            let text = String::from_utf8_lossy(&body).into_owned();
            log.lock().unwrap().push(Seen {
                method: method.to_string(),
                target: uri.to_string(),
                api_key: None,
                body: text.clone(),
            });
            let path = uri.path().to_string();
            let id = path.trim_start_matches("/api/v0/searches/").to_string();
            match method.as_str() {
                "POST" => {
                    let id = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v["id"].as_str().map(str::to_string))
                        .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                    records.lock().unwrap().insert(id.clone());
                    active.lock().unwrap().insert(id.clone());
                    made.lock().unwrap().push(id.clone());
                    let _ = gate.wait_for(|open| *open).await;
                    json_answer(json!({ "id": id }))
                }
                "PUT" => {
                    let _ = cancel_gate.wait_for(|open| *open).await;
                    if !records.lock().unwrap().contains(&id) {
                        return StatusCode::NOT_FOUND.into_response();
                    }
                    active.lock().unwrap().remove(&id);
                    cancelled.lock().unwrap().insert(id);
                    StatusCode::OK.into_response()
                }
                "DELETE" => {
                    if !cancelled.lock().unwrap().contains(&id) {
                        *premature.lock().unwrap() += 1;
                    }
                    if records.lock().unwrap().remove(&id) {
                        StatusCode::NO_CONTENT.into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                }
                _ if path.ends_with("/responses") => json_answer(json!([])),
                _ => json_answer(json!({ "isComplete": false })),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Held {
        seen,
        records,
        active,
        premature,
        created,
        open,
        cancel_open,
        port,
    }
}

async fn eventually(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..300 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("{what}");
}

/// Review (search-cancel-create): discarding a search whose create is still in flight must not
/// free its slot early or abandon the create. A start/discard loop stays within
/// `MAX_SEARCHES` creates; once slskd answers, each discarded search is cancelled (`PUT`) and
/// deleted by its exact id without being polled, so none keeps running in slskd, and only then
/// is the slot free again.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_search_discarded_during_its_create_keeps_its_slot_until_deleted(pool: PgPool) {
    let slskd = held(false, true).await;
    let limits = SearchLimits {
        deadline: Duration::from_secs(60),
        request_timeout: Duration::from_secs(5),
        poll_interval: Duration::from_millis(20),
        cleanup_timeout: Duration::from_secs(2),
        ..SearchLimits::default()
    };
    let (server, admin, user) = setup(pool, true, limits).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;

    let mut accepted = 0;
    for _ in 0..6 {
        let res = start(&server, &user, json!({ "query": "q" })).await;
        if res.status_code() == StatusCode::TOO_MANY_REQUESTS {
            continue;
        }
        assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
        accepted += 1;
        // Its create has reached slskd and is held there.
        eventually("create sent", || slskd.count("POST") >= accepted).await;
        assert_eq!(slskd.count("POST"), accepted);
        let id = res.json::<Value>()["searchId"]
            .as_str()
            .unwrap()
            .to_string();
        assert_eq!(
            delete(&server, &user, &id).await.status_code(),
            StatusCode::OK
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        accepted,
        aether_net::slskd::MAX_SEARCHES,
        "a discarded search freed its slot while its create was in flight"
    );
    assert_eq!(slskd.count("POST"), aether_net::slskd::MAX_SEARCHES);

    // slskd answers: each discarded search is cancelled, then its record deleted, by exact id.
    slskd.open.send_replace(true);
    eventually("records deleted", || slskd.records().is_empty()).await;
    assert!(
        slskd.active().is_empty(),
        "still running in slskd: {:?}",
        slskd.active()
    );
    assert_eq!(slskd.premature(), 0, "a DELETE preceded its cancel");
    let mut want = slskd.created.lock().unwrap().clone();
    want.sort();
    assert_eq!(
        slskd.targets("PUT"),
        want,
        "each created search cancelled once"
    );
    assert_eq!(
        slskd.targets("DELETE"),
        want,
        "each created search deleted once"
    );
    assert_eq!(slskd.count("GET"), 0, "a discarded search is not polled");

    // Only now are the slots free again.
    let mut again = None;
    for _ in 0..200 {
        let res = start(&server, &user, json!({ "query": "again" })).await;
        if res.status_code() == StatusCode::OK {
            again = Some(res);
            break;
        }
        assert_eq!(res.status_code(), StatusCode::TOO_MANY_REQUESTS);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(again.is_some(), "the slot never came back");
}

/// The residual (search-stop-cleanup): a discarded running search keeps its slot while its
/// remote cancel is unanswered (slskd may still be running it), is deleted only after the cancel
/// succeeds, and the cancel names only that search: the other one keeps running.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_discarded_search_keeps_its_slot_until_its_remote_cancel_is_answered(pool: PgPool) {
    let slskd = held(true, false).await;
    let limits = SearchLimits {
        deadline: Duration::from_secs(60),
        request_timeout: Duration::from_secs(5),
        poll_interval: Duration::from_millis(20),
        cleanup_timeout: Duration::from_secs(5),
        ..SearchLimits::default()
    };
    let (server, admin, user) = setup(pool, true, limits).await;
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let mut ids = Vec::new();
    for _ in 0..aether_net::slskd::MAX_SEARCHES {
        let res = start(&server, &user, json!({ "query": "q" })).await;
        assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
        ids.push(
            res.json::<Value>()["searchId"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    eventually("both polling", || slskd.count("GET") >= 2).await;
    assert_eq!(
        delete(&server, &user, &ids[0]).await.status_code(),
        StatusCode::OK
    );
    eventually("cancel sent", || slskd.count("PUT") == 1).await;
    // The cancel is held: the slot stays taken and the record is not deleted yet.
    for _ in 0..10 {
        let res = start(&server, &user, json!({ "query": "x" })).await;
        assert_eq!(res.status_code(), StatusCode::TOO_MANY_REQUESTS);
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        slskd.count("DELETE"),
        0,
        "deleted before its cancel answered"
    );
    assert_eq!(slskd.active().len(), 2);

    slskd.cancel_open.send_replace(true);
    eventually("record deleted", || slskd.count("DELETE") == 1).await;
    let created = slskd.created.lock().unwrap().clone();
    let first = &slskd.targets("PUT")[0];
    assert!(created.contains(first));
    assert_eq!(slskd.targets("DELETE"), std::slice::from_ref(first));
    assert_eq!(slskd.premature(), 0);
    let other: Vec<String> = created.into_iter().filter(|c| c != first).collect();
    assert_eq!(
        slskd.active(),
        other,
        "only the discarded search was cancelled"
    );
    assert_eq!(slskd.records(), other);
    let mut again = None;
    for _ in 0..200 {
        let res = start(&server, &user, json!({ "query": "again" })).await;
        if res.status_code() == StatusCode::OK {
            again = Some(res);
            break;
        }
        assert_eq!(res.status_code(), StatusCode::TOO_MANY_REQUESTS);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(again.is_some(), "the slot never came back");
}

/// D-401: an admin asks for an album; the server searches once, picks the lossless folder that
/// names it and queues its audio files into `<artist>/<album>/`. Members may not.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn an_album_grab_queues_the_best_folder(pool: PgPool) {
    let answers = json!([
        { "username": "mp3-peer", "hasFreeUploadSlot": true, "uploadSpeed": 9000, "queueLength": 0,
          "files": [
            { "filename": "M\\Bathory\\Octagon\\01 - A.mp3", "size": 9000000, "length": 240 },
            { "filename": "M\\Bathory\\Octagon\\02 - B.mp3", "size": 9000000, "length": 240 }
          ] },
        { "username": "flac-peer", "hasFreeUploadSlot": false, "uploadSpeed": 100, "queueLength": 3,
          "files": [
            { "filename": "M\\Bathory - Octagon [FLAC]\\01 - A.flac", "size": 30000000, "length": 240 },
            { "filename": "M\\Bathory - Octagon [FLAC]\\02 - B.flac", "size": 31000000, "length": 240 },
            { "filename": "M\\Bathory - Octagon [FLAC]\\folder.jpg", "size": 90000 }
          ] }
    ]);
    let slskd = stub(answers, true).await;
    let mut state: AppState = common::state(pool.clone())
        .with_slskd_search_limits(fast(Duration::from_secs(2)))
        .with_slskd_downloads(true);
    state = state.with_net(net(&pool));
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let (_, member) = common::user_with_token(&state, "ben").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let body = json!({ "artist": "Bathory", "album": "Octagon" });

    let refused = server
        .post("/api/soulseek/albums")
        .authorization_bearer(&member)
        .json(&body)
        .await;
    assert_eq!(refused.status_code(), StatusCode::FORBIDDEN);
    let res = server
        .post("/api/soulseek/albums")
        .authorization_bearer(&admin)
        .json(&body)
        .await;
    assert_eq!(res.status_code(), StatusCode::ACCEPTED, "{}", res.text());
    let id = res.json::<Value>()["id"].as_str().unwrap().to_string();
    let mut status = Value::Null;
    for _ in 0..200 {
        status = server
            .get(&format!("/api/soulseek/albums/{id}"))
            .authorization_bearer(&admin)
            .await
            .json();
        if status["state"] != "searching" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        status,
        json!({ "state": "queued", "files": 2, "skipped": 0, "done": 0, "failed": 0, "pending": 2 })
    );
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT remote_username, dest_rel FROM slskd_downloads ORDER BY dest_rel")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [
            (
                "flac-peer".to_string(),
                "Bathory/Octagon/01 - A.flac".to_string()
            ),
            (
                "flac-peer".to_string(),
                "Bathory/Octagon/02 - B.flac".to_string()
            ),
        ]
    );
    let other = server
        .get(&format!("/api/soulseek/albums/{id}"))
        .authorization_bearer(&member)
        .await;
    assert_eq!(other.status_code(), StatusCode::FORBIDDEN);
    // The status follows the downloads: one cancelled, one settled and pruned (gone).
    sqlx::query(
        "UPDATE slskd_downloads SET state = 'cancelled', finished_at = now() WHERE dest_rel LIKE '%01 - A.flac'",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("DELETE FROM slskd_downloads WHERE dest_rel LIKE '%02 - B.flac'")
        .execute(&pool)
        .await
        .unwrap();
    let status: Value = server
        .get(&format!("/api/soulseek/albums/{id}"))
        .authorization_bearer(&admin)
        .await
        .json();
    assert_eq!(
        status,
        json!({ "state": "queued", "files": 2, "skipped": 0, "done": 1, "failed": 1, "pending": 0 })
    );
}

/// D-412: the best peer gave nothing (refused or unreachable): the grab queues the next
/// peer's folder by itself; the status follows the new downloads.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_grab_turns_to_the_next_peer_when_the_first_gives_nothing(pool: PgPool) {
    let answers = json!([
        { "username": "busy-peer", "hasFreeUploadSlot": true, "uploadSpeed": 9000, "queueLength": 0,
          "files": [
            { "filename": "M\\Bathory\\Octagon\\01 - A.flac", "size": 30000000, "length": 240 },
            { "filename": "M\\Bathory\\Octagon\\02 - B.flac", "size": 31000000, "length": 240 }
          ] },
        { "username": "next-peer", "hasFreeUploadSlot": false, "uploadSpeed": 100, "queueLength": 3,
          "files": [
            { "filename": "S\\Bathory - Octagon\\1 A.flac", "size": 30000001, "length": 240 },
            { "filename": "S\\Bathory - Octagon\\2 B.flac", "size": 31000001, "length": 240 }
          ] }
    ]);
    let slskd = stub(answers, true).await;
    let mut state: AppState = common::state(pool.clone())
        .with_slskd_search_limits(fast(Duration::from_secs(2)))
        .with_slskd_downloads(true);
    state = state.with_net(net(&pool));
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let res = server
        .post("/api/soulseek/albums")
        .authorization_bearer(&admin)
        .json(&json!({ "artist": "Bathory", "album": "Octagon" }))
        .await;
    let id = res.json::<Value>()["id"].as_str().unwrap().to_string();
    let peers = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT DISTINCT remote_username FROM slskd_downloads ORDER BY 1",
        )
        .fetch_all(&pool)
        .await
        .unwrap()
    };
    for _ in 0..200 {
        if !peers().await.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(peers().await, ["busy-peer"]);
    // The peer refused one file and could not be reached for the other.
    sqlx::query(
        "UPDATE slskd_downloads SET state = 'failed', failure_reason = 'remote_rejected', finished_at = now()
         WHERE dest_rel LIKE '%01 - A.flac'",
    )
    .execute(&pool)
    .await
    .unwrap();
    for step in [
        "state = 'enqueue_sent'",
        "state = 'needs_reconcile', reconcile_reason = 'enqueue_unknown'",
    ] {
        sqlx::query(&format!(
            "UPDATE slskd_downloads SET {step} WHERE dest_rel LIKE '%02 - B.flac'"
        ))
        .execute(&pool)
        .await
        .unwrap();
    }
    let status = |server: &TestServer| {
        let req = server
            .get(&format!("/api/soulseek/albums/{id}"))
            .authorization_bearer(&admin);
        async move { req.await.json::<Value>() }
    };
    // A request waiting for a person counts as failed. The follower polls every 5 s and may
    // already be asking the next peer (`searching`) when this reads.
    let first = status(&server).await;
    if first["state"] != "searching" {
        assert_eq!(
            first,
            json!({ "state": "queued", "files": 2, "skipped": 0, "done": 0, "failed": 2, "pending": 0 })
        );
    }
    for _ in 0..100 {
        if peers().await.len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(peers().await, ["busy-peer", "next-peer"]);
    // The downloads are stored a moment before the grab follows them.
    let followed = json!({ "state": "queued", "files": 2, "skipped": 0, "done": 0, "failed": 0, "pending": 2 });
    let mut last = status(&server).await;
    for _ in 0..100 {
        if last == followed {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        last = status(&server).await;
    }
    assert_eq!(last, followed);
}

/// D-404: one song of an album, MP3 asked: the matching MP3 file, into `<artist>/<album>/`.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_track_grab_queues_one_file_of_the_asked_quality(pool: PgPool) {
    let answers = json!([
        { "username": "mp3-peer", "hasFreeUploadSlot": false, "uploadSpeed": 9000, "queueLength": 0,
          "files": [
            { "filename": "M\\Daft Punk\\RAM\\08 - Get Lucky.mp3", "size": 9600000, "length": 240 },
            { "filename": "M\\Daft Punk\\RAM\\09 - Beyond.mp3", "size": 9600000, "length": 240 }
          ] },
        { "username": "flac-peer", "hasFreeUploadSlot": true, "uploadSpeed": 100, "queueLength": 0,
          "files": [
            { "filename": "M\\Daft Punk\\RAM\\08 - Get Lucky.flac", "size": 30000000, "length": 240 }
          ] }
    ]);
    let slskd = stub(answers, true).await;
    let mut state: AppState = common::state(pool.clone())
        .with_slskd_search_limits(fast(Duration::from_secs(2)))
        .with_slskd_downloads(true);
    state = state.with_net(net(&pool));
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    configure(
        &server,
        &admin,
        json!({ "soulseekEnabled": true, "slskdUrl": slskd.url() }),
    )
    .await;
    let bad = server
        .post("/api/soulseek/albums")
        .authorization_bearer(&admin)
        .json(&json!({ "artist": "Daft Punk", "album": "RAM", "track": " " }))
        .await;
    assert_eq!(bad.status_code(), StatusCode::BAD_REQUEST);
    let res = server
        .post("/api/soulseek/albums")
        .authorization_bearer(&admin)
        .json(
            &json!({ "artist": "Daft Punk", "album": "Random Access Memories",
                       "track": "Get Lucky (feat. Pharrell Williams)", "quality": "mp3" }),
        )
        .await;
    assert_eq!(res.status_code(), StatusCode::ACCEPTED, "{}", res.text());
    let id = res.json::<Value>()["id"].as_str().unwrap().to_string();
    let mut status = Value::Null;
    for _ in 0..200 {
        status = server
            .get(&format!("/api/soulseek/albums/{id}"))
            .authorization_bearer(&admin)
            .await
            .json();
        if status["state"] != "searching" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        status,
        json!({ "state": "queued", "files": 1, "skipped": 0, "done": 0, "failed": 0, "pending": 1 })
    );
    let rows: Vec<(String, String)> =
        sqlx::query_as("SELECT remote_username, dest_rel FROM slskd_downloads")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        rows,
        [(
            "mp3-peer".to_string(),
            "Daft Punk/Random Access Memories/08 - Get Lucky.mp3".to_string()
        )]
    );
}
