use super::*;
use axum::{
    Router,
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri},
    response::IntoResponse,
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

const BATCH: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const FILE: &str = "2f8fad5b-d9cb-469f-a165-70867728950e";
const USER: &str = "peer/?#%";
const NAME: &str = "Music\\Album\\01.flac";
#[derive(Clone)]
struct Seen {
    method: Method,
    uri: String,
    key: Option<String>,
    body: Vec<u8>,
}
struct Stub {
    url: SlskdUrl,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Stub {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Stub {
    async fn new(status: u16, body: String, delay: Duration) -> Self {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let app = Router::new().fallback(
            move |method: Method, uri: Uri, headers: HeaderMap, bytes: Bytes| {
                let body = body.clone();
                let seen = recorded.clone();
                async move {
                    seen.lock().unwrap().push(Seen {
                        method,
                        uri: uri.to_string(),
                        key: headers
                            .get("x-api-key")
                            .map(|v| v.to_str().unwrap().to_string()),
                        body: bytes.to_vec(),
                    });
                    tokio::time::sleep(delay).await;
                    (
                        StatusCode::from_u16(status).unwrap(),
                        [
                            ("content-type", "application/json"),
                            ("location", "/unexpected-redirect"),
                        ],
                        body,
                    )
                        .into_response()
                }
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = SlskdUrl::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let task = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { url, seen, task }
    }
    fn client(&self) -> TransferClient {
        TransferClient::new(
            &self.url,
            SlskdApiKey::new("fixture-key").as_ref(),
            true,
            Duration::from_millis(200),
        )
        .unwrap()
    }
    fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}
fn req() -> BatchRequest {
    BatchRequest::new(Uuid::parse_str(BATCH).unwrap(), USER, NAME, 1234).unwrap()
}
fn file() -> Value {
    json!({"id":FILE,"batchId":BATCH,"username":USER,"filename":NAME,"size":1234,"bytesTransferred":1200,"state":"InProgress"})
}
fn batch() -> Value {
    json!({"id":BATCH,"username":USER,"transfers":[file()]})
}

#[tokio::test]
async fn creation_uses_stable_id_exact_identifier_and_sensitive_header() {
    let stub = Stub::new(
        201,
        json!({"batch":batch(),"failures":[]}).to_string(),
        Duration::ZERO,
    )
    .await;
    let result = stub.client().create(&req()).await.unwrap();
    assert!(
        matches!(result, CreateResult::Enqueued(ref t) if t.id == Uuid::parse_str(FILE).unwrap())
    );
    let seen = stub.seen();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].method, Method::POST);
    assert_eq!(seen[0].uri, "/api/v0/transfers/downloads/batches");
    assert_eq!(seen[0].key.as_deref(), Some("fixture-key"));
    assert_eq!(
        serde_json::from_slice::<Value>(&seen[0].body).unwrap(),
        json!({"id":BATCH,"username":USER,"files":[{"filename":NAME,"size":1234}],"options":{"destination":BATCH}})
    );
    assert_eq!(req().source_directory(), BATCH);
}

#[tokio::test]
async fn get_and_cancel_are_bound_to_the_specific_transfer_and_encoded_peer() {
    let stub = Stub::new(200, file().to_string(), Duration::ZERO).await;
    let client = stub.client();
    let id = Uuid::parse_str(FILE).unwrap();
    assert_eq!(client.transfer(&req(), id).await.unwrap().id, id);
    client.cancel(&req(), id).await.unwrap();
    let seen = stub.seen();
    assert_eq!(seen.len(), 2);
    let expected = format!("/api/v0/transfers/downloads/peer%2F%3F%23%25/{FILE}");
    assert_eq!(seen[0].uri, expected);
    assert_eq!(seen[1].uri, expected);
    assert_eq!(seen[1].method, Method::DELETE);
    assert!(seen.iter().all(|s| s.key.as_deref() == Some("fixture-key")));
}

#[tokio::test]
async fn batch_reconciliation_checks_identity_and_preserves_empty_batches() {
    let stub = Stub::new(200, batch().to_string(), Duration::ZERO).await;
    assert!(stub.client().batch(&req()).await.unwrap().is_some());
    assert_eq!(
        stub.seen()[0].uri,
        format!("/api/v0/transfers/downloads/batches/{BATCH}")
    );
    let mut empty = batch();
    empty["transfers"] = json!([]);
    let stub = Stub::new(200, empty.to_string(), Duration::ZERO).await;
    assert_eq!(stub.client().batch(&req()).await.unwrap(), None);
    for field in ["id", "username"] {
        let mut wrong = batch();
        wrong[field] = json!("wrong");
        let stub = Stub::new(200, wrong.to_string(), Duration::ZERO).await;
        assert_eq!(
            stub.client().batch(&req()).await,
            Err(TransferError::Unexpected)
        );
    }
}

#[tokio::test]
async fn creation_does_not_retry_duplicates_failures_or_ambiguous_answers() {
    for (status, body, expected) in [
        (409, json!({}), Ok(CreateResult::Duplicate)),
        (
            200,
            json!({"batch":{"id":BATCH,"username":USER,"transfers":[]},"failures":[{"filename":NAME,"message":"untrusted"}]}),
            Ok(CreateResult::Failed),
        ),
        (401, json!({}), Err(TransferError::Rejected)),
        (429, json!({}), Err(TransferError::Throttled)),
        (500, json!({}), Err(TransferError::AmbiguousCreate)),
        (201, json!({}), Err(TransferError::AmbiguousCreate)),
    ] {
        let stub = Stub::new(status, body.to_string(), Duration::ZERO).await;
        assert_eq!(stub.client().create(&req()).await, expected);
        assert_eq!(stub.seen().len(), 1, "creation must never retry");
    }
    let mut wrong = file();
    wrong["filename"] = json!("someone-elses-file");
    let stub = Stub::new(
        207,
        json!({"batch":{"id":BATCH,"username":USER,"transfers":[wrong]},"failures":[]}).to_string(),
        Duration::ZERO,
    )
    .await;
    assert_eq!(
        stub.client().create(&req()).await,
        Err(TransferError::AmbiguousCreate)
    );
}

#[tokio::test]
async fn read_and_cancel_not_found_have_distinct_meanings() {
    let stub = Stub::new(404, "{}".into(), Duration::ZERO).await;
    let client = stub.client();
    let id = Uuid::parse_str(FILE).unwrap();
    assert_eq!(client.batch(&req()).await, Err(TransferError::NotFound));
    assert_eq!(
        client.transfer(&req(), id).await,
        Err(TransferError::NotFound)
    );
    assert_eq!(client.cancel(&req(), id).await, Ok(()));
}

#[tokio::test]
async fn timeouts_body_caps_and_redirects_do_not_leak_or_retry() {
    for (status, body, delay) in [
        (302, "{}".into(), Duration::ZERO),
        (200, "x".repeat(262_145), Duration::ZERO),
        (200, batch().to_string(), Duration::from_secs(1)),
    ] {
        let stub = Stub::new(status, body, delay).await;
        assert_eq!(
            stub.client().create(&req()).await,
            Err(TransferError::AmbiguousCreate)
        );
        assert!(matches!(
            stub.client().batch(&req()).await,
            Err(TransferError::Unexpected | TransferError::NoAnswer)
        ));
        assert_eq!(
            stub.seen().len(),
            2,
            "one call per operation, no redirect or retry"
        );
    }
}

#[tokio::test]
async fn malformed_transfer_fields_and_foreign_ids_are_never_trusted() {
    let id = Uuid::parse_str(FILE).unwrap();
    for (field, value) in [
        ("batchId", json!(Uuid::new_v4())),
        ("id", json!(Uuid::new_v4())),
        ("username", json!("x".repeat(256))),
        ("filename", json!("x".repeat(1025))),
        ("size", json!(1235)),
        ("bytesTransferred", json!(-1)),
        ("bytesTransferred", json!(1235)),
        ("state", json!("x".repeat(129))),
    ] {
        let mut bad = file();
        bad[field] = value;
        let stub = Stub::new(200, bad.to_string(), Duration::ZERO).await;
        assert_eq!(
            stub.client().transfer(&req(), id).await,
            Err(TransferError::Unexpected)
        );
    }
    let stub = Stub::new(200, batch().to_string(), Duration::ZERO).await;
    let client = stub.client();
    assert!(client.key.as_ref().unwrap().is_sensitive());
    assert_eq!(
        client.cancel(&req(), Uuid::nil()).await,
        Err(TransferError::InvalidRequest)
    );
    assert!(stub.seen().is_empty());
}

#[test]
fn invalid_inputs_and_guard_fail_before_network_work() {
    for (user, name, size) in [
        ("..", NAME, 1),
        ("", NAME, 1),
        (USER, "", 1),
        (USER, NAME, 0),
        (USER, NAME, u64::MAX),
        ("bad\npeer", NAME, 1),
    ] {
        assert!(BatchRequest::new(Uuid::new_v4(), user, name, size).is_err());
    }
    assert!(BatchRequest::new(Uuid::new_v4(), &"ą".repeat(128), NAME, 1).is_err());
    assert!(BatchRequest::new(Uuid::new_v4(), USER, &"x".repeat(1025), 1).is_err());
    let url = SlskdUrl::parse("http://example.com").unwrap();
    assert!(matches!(
        crate::Net::disabled().slskd_transfers(&url, None),
        Err(TransferError::Disabled)
    ));
    assert!(matches!(
        TransferClient::new(&url, None, true, Duration::from_secs(1)),
        Err(TransferError::Refused)
    ));
}
