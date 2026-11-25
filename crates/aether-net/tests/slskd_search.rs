//! slskd search (M7 Task 2, D-292) against a local stand-in slskd on an ephemeral loopback port.
//! No real slskd or public host is contacted; every request is recorded. Upstream contract:
//! `backend/src/lib/soulseek/slskd-client.ts` `search()` at kima-hub `b927e30`.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aether_net::slskd::{
    SearchEnd, SearchError, SearchLimits, SearchResponse, SlskdApiKey, SlskdUrl, search,
};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

const ID: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    api_key: Option<String>,
    body: String,
}

/// What the stand-in answers, by request.
#[derive(Clone)]
struct Script {
    create: Arc<dyn Fn() -> Response + Send + Sync>,
    responses: Arc<dyn Fn() -> Response + Send + Sync>,
    status: Arc<dyn Fn() -> Response + Send + Sync>,
}

#[derive(Clone)]
struct Stub {
    seen: Arc<Mutex<Vec<Seen>>>,
    port: u16,
}

impl Stub {
    fn url(&self) -> SlskdUrl {
        SlskdUrl::parse(&format!("http://127.0.0.1:{}", self.port)).unwrap()
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
    fn deletes(&self) -> Vec<Seen> {
        self.seen()
            .into_iter()
            .filter(|s| s.method == "DELETE")
            .collect()
    }
}

fn json_answer(status: u16, body: Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap(),
        [(header::CONTENT_TYPE, "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn stub(script: Script) -> Stub {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let log = log.clone();
            let script = script.clone();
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
                let path = uri.path().to_string();
                match (method.as_str(), path.as_str()) {
                    ("POST", "/api/v0/searches") => (script.create)(),
                    ("GET", p) if p.ends_with("/responses") => (script.responses)(),
                    ("GET", _) => (script.status)(),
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

fn created() -> Arc<dyn Fn() -> Response + Send + Sync> {
    Arc::new(|| json_answer(200, json!({ "id": ID, "searchText": "x" })))
}

fn answers(v: Value) -> Arc<dyn Fn() -> Response + Send + Sync> {
    Arc::new(move || json_answer(200, v.clone()))
}

fn complete(done: bool) -> Arc<dyn Fn() -> Response + Send + Sync> {
    answers(json!({ "id": ID, "isComplete": done }))
}

fn fast() -> SearchLimits {
    SearchLimits {
        deadline: Duration::from_millis(800),
        request_timeout: Duration::from_millis(500),
        poll_interval: Duration::from_millis(20),
        cleanup_timeout: Duration::from_millis(500),
        ..SearchLimits::default()
    }
}

fn sample_responses() -> Value {
    json!([
        {
            "username": "peer-a",
            "hasFreeUploadSlot": true,
            "uploadSpeed": 1000,
            "queueLength": 2,
            "token": 7,
            "files": [
                { "filename": "Music\\Artist\\Album\\01 - Song.flac", "size": 30000000,
                  "length": 240, "sampleRate": 44100, "bitDepth": 16 },
                { "filename": "Music\\Artist\\Album\\02 - Locked.flac", "size": 1, "isLocked": true }
            ]
        },
        { "username": "peer-a", "hasFreeUploadSlot": false, "files": [ { "filename": "dup.mp3", "size": 5 } ] },
        { "username": "peer-b", "hasFreeUploadSlot": false, "files": [ { "filename": "b/x.mp3", "size": 0 } ] }
    ])
}

async fn run(
    stub: &Stub,
    limits: SearchLimits,
) -> (Result<SearchEnd, SearchError>, Vec<SearchResponse>) {
    let key = SlskdApiKey::new("sk-synthetic").unwrap();
    let mut got = Vec::new();
    let end = search(
        &stub.url(),
        Some(&key),
        "artist song",
        &limits,
        true,
        std::future::pending(),
        |r| got.push(r),
    )
    .await;
    (end, got)
}

#[tokio::test]
async fn search_uses_the_upstream_wire_and_cleans_up() {
    let stub = stub(Script {
        create: created(),
        responses: answers(sample_responses()),
        status: complete(true),
    })
    .await;
    let (end, got) = run(&stub, fast()).await;
    assert_eq!(end, Ok(SearchEnd::Complete));

    let seen = stub.seen();
    let mut post: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert_eq!(seen[0].method, "POST");
    assert_eq!(seen[0].target, "/api/v0/searches");
    // The caller names the search (slskd 0.26.2 `SearchRequest.Id`), so an unanswered create
    // can still be deleted; the id slskd answers is the one used afterwards.
    let sent_id = post["id"].take();
    assert!(uuid::Uuid::parse_str(sent_id.as_str().unwrap()).is_ok());
    assert_eq!(
        post,
        json!({ "id": null, "searchText": "artist song", "responseLimit": 100 })
    );
    assert_eq!(seen[1].target, format!("/api/v0/searches/{ID}/responses"));
    assert_eq!(seen[2].target, format!("/api/v0/searches/{ID}"));
    assert_eq!(seen.last().unwrap().method, "DELETE");
    assert_eq!(
        seen.last().unwrap().target,
        format!("/api/v0/searches/{ID}")
    );
    assert!(
        seen.iter()
            .all(|s| s.api_key.as_deref() == Some("sk-synthetic"))
    );

    // First response per user; locked files dropped; metadata kept for the later download.
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].username, "peer-a");
    assert!(got[0].has_free_upload_slot);
    assert_eq!(got[0].upload_speed, 1000);
    assert_eq!(got[0].queue_length, 2);
    assert_eq!(got[0].files.len(), 1);
    let f = &got[0].files[0];
    assert_eq!(f.filename, "Music\\Artist\\Album\\01 - Song.flac");
    assert_eq!(f.size, 30_000_000);
    assert_eq!(f.length, Some(240));
    assert_eq!(f.sample_rate, Some(44100));
    assert_eq!(f.bit_depth, Some(16));
    assert_eq!(f.bitrate, 1000);
    assert_eq!(got[1].username, "peer-b");
    assert_eq!(got[1].files[0].bitrate, 0);
}

#[tokio::test]
async fn a_search_id_that_is_not_a_uuid_is_never_put_into_a_path() {
    let stub = stub(Script {
        create: answers(json!({ "id": "../../application" })),
        responses: answers(json!([])),
        status: complete(true),
    })
    .await;
    let (end, _) = run(&stub, fast()).await;
    assert_eq!(end, Err(SearchError::Unexpected));
    // slskd answered, so whatever it created is under the id the caller sent: deleted once.
    let seen = stub.seen();
    let sent: Value = serde_json::from_str(&seen[0].body).unwrap();
    let own = format!("/api/v0/searches/{}", sent["id"].as_str().unwrap());
    assert_eq!(seen.len(), 2, "create and one delete: {seen:?}");
    assert_eq!(
        (seen[1].method.as_str(), seen[1].target.as_str()),
        ("DELETE", own.as_str())
    );
    assert!(seen.iter().all(|s| !s.target.contains("application")));
}

#[tokio::test]
async fn the_deadline_ends_an_unfinished_search_and_deletes_it() {
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([])),
        status: complete(false),
    })
    .await;
    let started = Instant::now();
    let (end, _) = run(&stub, fast()).await;
    assert_eq!(end, Ok(SearchEnd::TimedOut));
    assert!(started.elapsed() < Duration::from_millis(800 + 600));
    assert_eq!(stub.deletes().len(), 1);
    // Polls are spaced, not a busy loop: at most deadline / interval rounds of two requests.
    assert!(stub.seen().len() <= 2 + 2 * (800 / 20) + 1);
}

#[tokio::test]
async fn an_oversized_responses_answer_is_an_error_and_still_deleted() {
    let big = "x".repeat(4096);
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([{ "username": "p", "files": [{ "filename": big, "size": 1 }] }])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(
        &stub,
        SearchLimits {
            max_responses_body: 1024,
            ..fast()
        },
    )
    .await;
    assert_eq!(end, Err(SearchError::Unexpected));
    assert!(got.is_empty());
    assert_eq!(stub.deletes().len(), 1);
}

#[tokio::test]
async fn the_file_cap_bounds_one_search() {
    let files: Vec<Value> = (0..10)
        .map(|i| json!({ "filename": format!("f{i}.mp3"), "size": 1 }))
        .collect();
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([
            { "username": "a", "files": files },
            { "username": "b", "files": files }
        ])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(
        &stub,
        SearchLimits {
            max_files: 4,
            ..fast()
        },
    )
    .await;
    assert_eq!(end, Ok(SearchEnd::Capped));
    assert_eq!(stub.deletes().len(), 1);
    assert_eq!(got.iter().map(|r| r.files.len()).sum::<usize>(), 4);
}

fn file(name: impl Into<Value>) -> Value {
    json!({ "filename": name.into(), "size": 1 })
}

/// Review I-1: a peer name repeated into every result row. 16 KiB x 512 files fits the 1 MiB
/// body cap but would format to 8 MiB of usernames; the whole response is skipped instead.
#[tokio::test]
async fn an_oversized_username_skips_the_whole_response() {
    let big = "u".repeat(16 * 1024);
    let files: Vec<Value> = (0..512).map(|i| file(format!("f{i}.mp3"))).collect();
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([
            { "username": big, "files": files },
            { "username": "ok", "files": [file("a.mp3")] }
        ])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(&stub, fast()).await;
    assert_eq!(end, Ok(SearchEnd::Complete));
    assert_eq!(got.len(), 1, "only the valid peer");
    assert_eq!(got[0].username, "ok");
    assert_eq!(got[0].files.len(), 1);
    assert_eq!(stub.deletes().len(), 1);
}

#[tokio::test]
async fn blank_or_missing_usernames_are_skipped() {
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([
            { "username": "", "files": [file("a.mp3")] },
            { "username": " \t", "files": [file("b.mp3")] },
            { "files": [file("c.mp3")] },
            { "username": "ok", "files": [file("d.mp3")] }
        ])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(&stub, fast()).await;
    assert_eq!(end, Ok(SearchEnd::Complete));
    let users: Vec<&str> = got.iter().map(|r| r.username.as_str()).collect();
    assert_eq!(users, ["ok"]);
    assert_eq!(stub.deletes().len(), 1);
}

/// Byte bounds on UTF-8 text: 255-byte username and 1024-byte filename are kept whole, one byte
/// more is skipped (never truncated); bad files are dropped, valid siblings kept in order.
#[tokio::test]
async fn usernames_and_filenames_are_bounded_in_utf8_bytes() {
    let user_max = format!("{}a", "é".repeat(127)); // 255 bytes
    let user_over = "é".repeat(128); // 256 bytes
    let name_max = "ü".repeat(512); // 1024 bytes
    let name_over = format!("{}a", "ü".repeat(512)); // 1025 bytes
    assert_eq!((user_max.len(), user_over.len()), (255, 256));
    assert_eq!((name_max.len(), name_over.len()), (1024, 1025));
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([
            { "username": user_over, "files": [file("x.mp3")] },
            { "username": user_max, "files": [
                file(name_over.clone()),
                file(name_max.clone()),
                file(""),
                file("  "),
                { "size": 1 },
                file("ok.mp3")
            ] }
        ])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(&stub, fast()).await;
    assert_eq!(end, Ok(SearchEnd::Complete));
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].username, user_max);
    let names: Vec<&str> = got[0].files.iter().map(|f| f.filename.as_str()).collect();
    assert_eq!(names, [name_max.as_str(), "ok.mp3"]);
    assert_eq!(stub.deletes().len(), 1);
}

/// Skipped files do not use up the file cap.
#[tokio::test]
async fn invalid_files_do_not_consume_the_file_cap() {
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([
            { "username": "a", "files": [file(""), file("x".repeat(1025)), file("1.mp3"), file("2.mp3")] }
        ])),
        status: complete(true),
    })
    .await;
    let (end, got) = run(
        &stub,
        SearchLimits {
            max_files: 2,
            ..fast()
        },
    )
    .await;
    assert_eq!(end, Ok(SearchEnd::Capped));
    let names: Vec<&str> = got[0].files.iter().map(|f| f.filename.as_str()).collect();
    assert_eq!(names, ["1.mp3", "2.mp3"]);
    assert_eq!(stub.deletes().len(), 1);
}

#[tokio::test]
async fn a_rejected_key_stops_the_search() {
    let stub = stub(Script {
        create: Arc::new(|| json_answer(401, json!({}))),
        responses: answers(json!([])),
        status: complete(true),
    })
    .await;
    let (end, _) = run(&stub, fast()).await;
    assert_eq!(end, Err(SearchError::Rejected));
    assert_eq!(stub.seen().len(), 1);
}

#[tokio::test]
async fn a_redirect_is_not_followed() {
    let stub = stub(Script {
        create: Arc::new(|| {
            (
                StatusCode::TEMPORARY_REDIRECT,
                [(header::LOCATION, "http://127.0.0.1:9/")],
            )
                .into_response()
        }),
        responses: answers(json!([])),
        status: complete(true),
    })
    .await;
    let (end, _) = run(&stub, fast()).await;
    assert_eq!(end, Err(SearchError::Unexpected));
    // Not followed; the answered create is deleted once under the caller's own id.
    let seen = stub.seen();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert_eq!(seen[1].method, "DELETE");
    assert!(seen[1].target.starts_with("/api/v0/searches/"));
}

#[tokio::test]
async fn the_network_guard_refuses_a_real_host_before_sending() {
    let url = SlskdUrl::parse("http://slskd.example.invalid:5030").unwrap();
    let end = search(
        &url,
        None,
        "q",
        &fast(),
        true,
        std::future::pending(),
        |_| {},
    )
    .await;
    assert_eq!(end, Err(SearchError::Refused));
}

#[tokio::test]
async fn a_cancelled_search_is_still_deleted() {
    let stub = stub(Script {
        create: created(),
        responses: answers(json!([])),
        status: complete(false),
    })
    .await;
    let s2 = stub.clone();
    let task = tokio::spawn(async move {
        let limits = SearchLimits {
            deadline: Duration::from_secs(30),
            ..fast()
        };
        search(
            &s2.url(),
            None,
            "q",
            &limits,
            true,
            std::future::pending(),
            |_| {},
        )
        .await
    });
    // Wait until polling has started, then cancel.
    for _ in 0..100 {
        if stub.seen().len() >= 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    task.abort();
    let _ = task.await;
    for _ in 0..100 {
        if !stub.deletes().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(stub.deletes().len(), 1);
    assert_eq!(stub.deletes()[0].target, format!("/api/v0/searches/{ID}"));
}

// ---- Uncertain creation (search-cancel-create). A stand-in that, like slskd 0.26.2, creates
// the search under the caller's `id` (or its own when none is sent) whether or not its answer
// ever reaches the caller, and deletes only a search it has (204, else 404). ----

/// How the stand-in treats a create request.
#[derive(Clone, Copy)]
struct Create {
    /// When the search exists, after the request arrived (it keeps going if the caller leaves).
    exists_after: Duration,
    /// When the answer is sent; `None`: never.
    answer_after: Option<Duration>,
    /// The answer's status (2xx answers `{id}`).
    status: u16,
}

#[derive(Clone)]
struct Remote {
    seen: Arc<Mutex<Vec<Seen>>>,
    live: Arc<Mutex<std::collections::HashSet<String>>>,
    port: u16,
}

impl Remote {
    fn url(&self) -> SlskdUrl {
        SlskdUrl::parse(&format!("http://127.0.0.1:{}", self.port)).unwrap()
    }
    fn live(&self) -> Vec<String> {
        self.live.lock().unwrap().iter().cloned().collect()
    }
    fn methods(&self, method: &str) -> Vec<Seen> {
        self.seen
            .lock()
            .unwrap()
            .iter()
            .filter(|s| s.method == method)
            .cloned()
            .collect()
    }
}

async fn remote(create: Create) -> Remote {
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let live: Arc<Mutex<std::collections::HashSet<String>>> = Arc::default();
    let (log, set) = (seen.clone(), live.clone());
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let (log, set) = (log.clone(), set.clone());
            async move {
                let text = String::from_utf8_lossy(&body).into_owned();
                log.lock().unwrap().push(Seen {
                    method: method.to_string(),
                    target: uri.to_string(),
                    api_key: headers
                        .get("x-api-key")
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string),
                    body: text.clone(),
                });
                let path = uri.path().to_string();
                match method.as_str() {
                    "POST" => {
                        let id = serde_json::from_str::<Value>(&text)
                            .ok()
                            .and_then(|v| v["id"].as_str().map(str::to_string))
                            .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                        let made = set.clone();
                        let made_id = id.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(create.exists_after).await;
                            made.lock().unwrap().insert(made_id);
                        });
                        let Some(after) = create.answer_after else {
                            std::future::pending::<()>().await;
                            unreachable!()
                        };
                        tokio::time::sleep(after).await;
                        json_answer(create.status, json!({ "id": id }))
                    }
                    "DELETE" => {
                        let id = path.trim_start_matches("/api/v0/searches/");
                        if set.lock().unwrap().remove(id) {
                            StatusCode::NO_CONTENT.into_response()
                        } else {
                            StatusCode::NOT_FOUND.into_response()
                        }
                    }
                    _ if path.ends_with("/responses") => json_answer(200, json!([])),
                    _ => json_answer(200, json!({ "isComplete": false })),
                }
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Remote { seen, live, port }
}

/// The posted caller id (slskd 0.26.2 `SearchRequest.Id`).
fn posted_id(remote: &Remote) -> String {
    let post = &remote.methods("POST")[0];
    serde_json::from_str::<Value>(&post.body).unwrap()["id"]
        .as_str()
        .expect("the create names its search")
        .to_string()
}

async fn search_remote(remote: &Remote, limits: SearchLimits) -> Result<SearchEnd, SearchError> {
    search(
        &remote.url(),
        None,
        "q",
        &limits,
        true,
        std::future::pending(),
        |_| {},
    )
    .await
}

/// No answer within the request time: the search may exist. It is deleted by the id the caller
/// sent before `search` returns (the caller's slot is held until then). One create only.
#[tokio::test]
async fn an_unanswered_create_is_deleted_by_its_own_id_before_returning() {
    let remote = remote(Create {
        exists_after: Duration::ZERO,
        answer_after: None,
        status: 200,
    })
    .await;
    let limits = SearchLimits {
        request_timeout: Duration::from_millis(300),
        cleanup_timeout: Duration::from_millis(1500),
        ..fast()
    };
    let end = search_remote(&remote, limits).await;
    assert_eq!(end, Err(SearchError::NoAnswer));
    assert!(remote.live().is_empty(), "orphaned: {:?}", remote.live());
    assert_eq!(remote.methods("POST").len(), 1, "never re-created");
    let own = format!("/api/v0/searches/{}", posted_id(&remote));
    assert!(remote.methods("DELETE").iter().all(|d| d.target == own));
    assert!(
        remote.methods("GET").is_empty(),
        "an unconfirmed search is not polled"
    );
}

/// slskd may process the create after the caller gave up: a 404 then is not proof of absence.
/// Deletion keeps retrying (spaced, bounded by `cleanup_timeout`) until it removes the search.
#[tokio::test]
async fn a_create_processed_after_the_timeout_is_still_deleted() {
    let remote = remote(Create {
        exists_after: Duration::from_millis(600),
        answer_after: None,
        status: 200,
    })
    .await;
    let limits = SearchLimits {
        request_timeout: Duration::from_millis(300),
        poll_interval: Duration::from_millis(50),
        cleanup_timeout: Duration::from_millis(2000),
        ..fast()
    };
    let started = Instant::now();
    let end = search_remote(&remote, limits).await;
    assert_eq!(end, Err(SearchError::NoAnswer));
    // Past the late creation: nothing may be left behind.
    tokio::time::sleep_until((started + Duration::from_millis(800)).into()).await;
    assert!(remote.live().is_empty(), "orphaned: {:?}", remote.live());
    let deletes = remote.methods("DELETE");
    assert!(deletes.len() >= 2, "a first 404 did not end the cleanup");
    // Spaced, not a busy loop, and bounded.
    assert!(deletes.len() <= 2000 / 50 + 1, "{}", deletes.len());
    assert!(started.elapsed() < Duration::from_millis(300 + 2000 + 500));
    assert_eq!(remote.methods("POST").len(), 1, "never re-created");
}

/// An error answer after slskd stored the search (0.26.2 keeps an `Errored` record when
/// starting fails, e.g. 409 while disconnected): deleted once by the caller's id.
#[tokio::test]
async fn an_answered_create_error_is_deleted_once() {
    let remote = remote(Create {
        exists_after: Duration::ZERO,
        answer_after: Some(Duration::from_millis(50)),
        status: 409,
    })
    .await;
    let end = search_remote(&remote, fast()).await;
    assert_eq!(end, Err(SearchError::Unexpected));
    assert!(remote.live().is_empty(), "orphaned: {:?}", remote.live());
    let own = format!("/api/v0/searches/{}", posted_id(&remote));
    let deletes = remote.methods("DELETE");
    assert_eq!(deletes.len(), 1, "{deletes:?}");
    assert_eq!(deletes[0].target, own);
}

// ---- `stop` (owner discard, session expiry/eviction, shutdown). ----

#[tokio::test]
async fn a_stop_before_the_create_sends_nothing() {
    let remote = remote(Create {
        exists_after: Duration::ZERO,
        answer_after: Some(Duration::ZERO),
        status: 200,
    })
    .await;
    let end = search(&remote.url(), None, "q", &fast(), true, async {}, |_| {}).await;
    assert_eq!(end, Ok(SearchEnd::Stopped));
    assert!(remote.seen.lock().unwrap().is_empty());
}

/// The review race: a stop while the create is in flight must neither drop the create (its
/// search would be orphaned) nor return early (the caller would free its slot). The search
/// returns after slskd answers and its exact search is deleted, without polling.
#[tokio::test]
async fn a_stop_during_the_create_waits_for_its_answer_then_deletes_it() {
    let remote = remote(Create {
        exists_after: Duration::ZERO,
        answer_after: Some(Duration::from_millis(400)),
        status: 200,
    })
    .await;
    let limits = SearchLimits {
        deadline: Duration::from_secs(30),
        request_timeout: Duration::from_secs(2),
        ..fast()
    };
    let started = Instant::now();
    let stop = tokio::time::sleep(Duration::from_millis(50));
    let end = search(&remote.url(), None, "q", &limits, true, stop, |_| {}).await;
    assert_eq!(end, Ok(SearchEnd::Stopped));
    assert!(
        started.elapsed() >= Duration::from_millis(380),
        "returned before the answer"
    );
    assert!(remote.live().is_empty(), "orphaned: {:?}", remote.live());
    let deletes = remote.methods("DELETE");
    assert_eq!(deletes.len(), 1, "{deletes:?}");
    assert_eq!(
        deletes[0].target,
        format!("/api/v0/searches/{}", posted_id(&remote))
    );
    assert!(
        remote.methods("GET").is_empty(),
        "a stopped search is not polled"
    );
    assert_eq!(remote.methods("POST").len(), 1);
}

#[tokio::test]
async fn a_stop_while_polling_ends_it_promptly_and_deletes_it() {
    let remote = remote(Create {
        exists_after: Duration::ZERO,
        answer_after: Some(Duration::ZERO),
        status: 200,
    })
    .await;
    let limits = SearchLimits {
        deadline: Duration::from_secs(30),
        ..fast()
    };
    let started = Instant::now();
    let stop = tokio::time::sleep(Duration::from_millis(200));
    let end = search(&remote.url(), None, "q", &limits, true, stop, |_| {}).await;
    assert_eq!(end, Ok(SearchEnd::Stopped));
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!remote.methods("GET").is_empty(), "it was polling");
    assert!(remote.live().is_empty(), "orphaned: {:?}", remote.live());
    let deletes = remote.methods("DELETE");
    assert_eq!(deletes.len(), 1, "{deletes:?}");
    assert_eq!(
        deletes[0].target,
        format!("/api/v0/searches/{}", posted_id(&remote))
    );
}
