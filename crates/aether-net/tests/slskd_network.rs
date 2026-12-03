//! The Soulseek network state and the explicit connect/disconnect commands of an slskd instance
//! (M7, D-306) against a local stand-in on an ephemeral loopback port that records every request.
//! Pinned contract: slskd 0.26.2 (tree e472ecd7) `ApplicationController.State` (`GET
//! /api/v0/application`, any role), `ServerController.Connect` (`PUT /api/v0/server`: 200 started,
//! 205 restarted) and `.Disconnect` (`DELETE /api/v0/server`, JSON string body, 204); the server
//! controller needs the Administrator role (403 otherwise). No real slskd is contacted.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_net::slskd::network::{
    Command, CommandOutcome, MAX_USERNAME_BYTES, NetworkState, NetworkStatus, StatusRead,
    read_status, send_command,
};
use aether_net::slskd::{SlskdApiKey, SlskdUrl};
use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    api_key: Option<String>,
    content_type: Option<String>,
    body: String,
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
}

async fn stub<F>(answer: F) -> Stub
where
    F: Fn() -> Response + Clone + Send + Sync + 'static,
{
    let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let log = log.clone();
            let answer = answer.clone();
            async move {
                let get = |name: &str| {
                    headers
                        .get(name)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string)
                };
                log.lock().unwrap().push(Seen {
                    method: method.to_string(),
                    target: uri.to_string(),
                    api_key: get("x-api-key"),
                    content_type: get("content-type"),
                    body: String::from_utf8_lossy(&body).into_owned(),
                });
                answer()
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { seen, port }
}

fn answer(status: u16, body: Value) -> impl Fn() -> Response + Clone {
    move || {
        (
            StatusCode::from_u16(status).unwrap(),
            [(header::CONTENT_TYPE, "application/json")],
            body.to_string(),
        )
            .into_response()
    }
}

fn empty(status: u16) -> impl Fn() -> Response + Clone {
    move || StatusCode::from_u16(status).unwrap().into_response()
}

/// A 0.26.2 `State` with the given server flags string and watchdog.
fn state(flags: &str, username: Option<&str>, watchdog: bool, attempting: bool) -> Value {
    let has = |f: &str| flags.split(", ").any(|x| x == f);
    json!({
        "version": { "full": "0.26.2", "current": "0.26.2" },
        "pendingReconnect": false,
        "pendingRestart": false,
        "server": {
            "address": "vps.slsknet.org:2271",
            "ipEndPoint": "1.2.3.4:2271",
            "state": flags,
            "isConnected": has("Connected"),
            "isConnecting": has("Connecting"),
            "isLoggedIn": has("LoggedIn"),
            "isLoggingIn": has("LoggingIn"),
            "isTransitioning": has("Connecting") || has("Disconnecting") || has("LoggingIn"),
        },
        "connectionWatchdog": {
            "isEnabled": watchdog,
            "isAttemptingConnection": attempting,
            "isAwaitingVpn": false,
            "nextAttemptAt": if attempting { json!("2026-11-25T12:00:00Z") } else { Value::Null },
        },
        "user": { "username": username, "privileges": { "isPrivileged": false } },
        "shares": {},
        "users": [],
    })
}

const T: Duration = Duration::from_secs(5);

fn key(s: &str) -> SlskdApiKey {
    SlskdApiKey::new(s).unwrap()
}

fn status(read: StatusRead) -> NetworkStatus {
    match read {
        StatusRead::Status(s) => s,
        other => panic!("not a status: {other:?}"),
    }
}

#[tokio::test]
async fn logged_in_state_names_the_account_and_reads_only_application() {
    let s = stub(answer(
        200,
        state("Connected, LoggedIn", Some("aether-user"), false, false),
    ))
    .await;
    let got = status(read_status(&s.url(), Some(&key("k-1")), false, T).await);
    assert_eq!(got.state, NetworkState::LoggedIn);
    assert_eq!(got.username.as_deref(), Some("aether-user"));
    assert!(!got.retrying && !got.attempting && !got.pending_reconnect);
    let seen = s.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].method, "GET");
    assert_eq!(seen[0].target, "/api/v0/application");
    assert_eq!(seen[0].api_key.as_deref(), Some("k-1"));
}

#[tokio::test]
async fn each_server_state_is_classified() {
    for (flags, watchdog, attempting, want) in [
        ("Disconnected", false, false, NetworkState::Disconnected),
        ("Disconnected", true, true, NetworkState::Disconnected),
        ("Connecting", true, true, NetworkState::Connecting),
        ("Connected, LoggingIn", true, true, NetworkState::LoggingIn),
        ("Connected", false, false, NetworkState::Connected),
        ("Disconnecting", false, false, NetworkState::Disconnecting),
        ("Connected, LoggedIn", false, false, NetworkState::LoggedIn),
    ] {
        let s = stub(answer(200, state(flags, Some("u"), watchdog, attempting))).await;
        let got = status(read_status(&s.url(), None, false, T).await);
        assert_eq!(got.state, want, "{flags}");
        assert_eq!(got.retrying, watchdog, "{flags}");
        assert_eq!(got.attempting, attempting, "{flags}");
        // The account is named only while it is logged in.
        assert_eq!(
            got.username.is_some(),
            want == NetworkState::LoggedIn,
            "{flags}"
        );
    }
}

#[tokio::test]
async fn pending_reconnect_and_missing_parts_are_read_conservatively() {
    let mut v = state("Connected, LoggedIn", Some("u"), false, false);
    v["pendingReconnect"] = json!(true);
    let s = stub(answer(200, v)).await;
    assert!(status(read_status(&s.url(), None, false, T).await).pending_reconnect);
    // No server part at all: not connected, never an error that hides the instance.
    let s = stub(answer(200, json!({ "version": {} }))).await;
    let got = status(read_status(&s.url(), None, false, T).await);
    assert_eq!(got.state, NetworkState::Disconnected);
    assert_eq!(got.username, None);
}

#[tokio::test]
async fn an_unusable_account_name_is_left_out() {
    let long = "n".repeat(MAX_USERNAME_BYTES + 1);
    for bad in ["", "   ", "a\u{7}b", "line\nbreak", long.as_str()] {
        let s = stub(answer(
            200,
            state("Connected, LoggedIn", Some(bad), false, false),
        ))
        .await;
        let got = status(read_status(&s.url(), None, false, T).await);
        assert_eq!(got.state, NetworkState::LoggedIn);
        assert_eq!(got.username, None, "{bad:?}");
    }
    let edge = "ż".repeat(MAX_USERNAME_BYTES / 2);
    let s = stub(answer(
        200,
        state("Connected, LoggedIn", Some(&edge), false, false),
    ))
    .await;
    assert_eq!(
        status(read_status(&s.url(), None, false, T).await).username,
        Some(edge)
    );
}

#[tokio::test]
async fn refused_key_error_status_and_bad_bodies_are_not_a_state() {
    for (status_code, body, want) in [
        (401, json!({}), StatusRead::Rejected),
        (403, json!({}), StatusRead::Rejected),
        (500, json!({ "error": "x" }), StatusRead::Unexpected),
        (200, json!("not an object"), StatusRead::Unexpected),
        (
            200,
            json!({ "server": { "state": 7 } }),
            StatusRead::Unexpected,
        ),
    ] {
        let s = stub(answer(status_code, body.clone())).await;
        assert_eq!(
            read_status(&s.url(), None, false, T).await,
            want,
            "{status_code} {body}"
        );
    }
    let big = "x".repeat(300 * 1024);
    let s = stub(move || (StatusCode::OK, big.clone()).into_response()).await;
    assert_eq!(
        read_status(&s.url(), None, false, T).await,
        StatusRead::Unexpected
    );
}

#[tokio::test]
async fn silent_instance_is_no_answer_and_guard_refuses_real_hosts() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let held = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(30)).await;
        drop(socket);
    });
    let url = SlskdUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    assert_eq!(
        read_status(&url, None, false, Duration::from_millis(150)).await,
        StatusRead::NoAnswer
    );
    held.abort();
    let real = SlskdUrl::parse("http://192.0.2.1:5030").unwrap();
    assert_eq!(
        read_status(&real, Some(&key("k")), true, T).await,
        StatusRead::Refused
    );
    assert_eq!(
        send_command(&real, Some(&key("k")), Command::Connect, true, T).await,
        CommandOutcome::Refused
    );
}

#[tokio::test]
async fn connect_is_one_put_to_the_server_resource() {
    for (code, want) in [
        (200, CommandOutcome::Accepted),
        (205, CommandOutcome::Restarted),
    ] {
        let s = stub(empty(code)).await;
        let got = send_command(&s.url(), Some(&key("adm-1")), Command::Connect, false, T).await;
        assert_eq!(got, want, "{code}");
        let seen = s.seen();
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0].method, "PUT");
        assert_eq!(seen[0].target, "/api/v0/server");
        assert_eq!(seen[0].api_key.as_deref(), Some("adm-1"));
        assert_eq!(seen[0].body, "", "connect carries nothing");
    }
}

#[tokio::test]
async fn disconnect_is_one_delete_with_a_json_string_message() {
    let s = stub(empty(204)).await;
    let got = send_command(&s.url(), Some(&key("adm-1")), Command::Disconnect, false, T).await;
    assert_eq!(got, CommandOutcome::Accepted);
    let seen = s.seen();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0].method, "DELETE");
    assert_eq!(seen[0].target, "/api/v0/server");
    assert_eq!(seen[0].content_type.as_deref(), Some("application/json"));
    // `[FromBody] string message`: a JSON string, never credentials.
    let body: Value = serde_json::from_str(&seen[0].body).unwrap();
    assert!(body.is_string(), "{body}");
}

#[tokio::test]
async fn command_refusals_are_told_apart() {
    for (code, want) in [
        (401, CommandOutcome::Rejected),
        // Readwrite/readonly key: the server controller needs the Administrator role.
        (403, CommandOutcome::Forbidden),
        (404, CommandOutcome::Unexpected),
        (500, CommandOutcome::Unexpected),
        (302, CommandOutcome::Unexpected),
    ] {
        for command in [Command::Connect, Command::Disconnect] {
            let s = stub(empty(code)).await;
            let got = send_command(&s.url(), Some(&key("k")), command, false, T).await;
            assert_eq!(got, want, "{code} {command:?}");
            assert_eq!(s.seen().len(), 1, "never repeated");
        }
    }
}

#[tokio::test]
async fn a_lost_answer_is_unknown_and_never_repeated() {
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
    let url = SlskdUrl::parse(&format!("http://127.0.0.1:{port}")).unwrap();
    for command in [Command::Connect, Command::Disconnect] {
        let got = send_command(&url, None, command, false, Duration::from_millis(150)).await;
        assert_eq!(got, CommandOutcome::Unknown, "{command:?}");
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(*accepted.lock().unwrap(), 2, "one connection per command");
    held.abort();
}

#[test]
fn status_debug_holds_no_secret_and_commands_name_themselves() {
    let s = NetworkStatus {
        state: NetworkState::LoggedIn,
        username: Some("acct".into()),
        retrying: false,
        attempting: false,
        pending_reconnect: false,
    };
    // The account name is not a secret, but nothing else is carried.
    assert!(format!("{s:?}").contains("LoggedIn"));
    assert_eq!(format!("{:?}", Command::Connect), "Connect");
}
