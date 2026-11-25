//! D-307: the reads the managed account save relies on, against a local stand-in that records
//! every request. Pinned contract slskd 0.26.2 (tree e472ecd7): `OptionsController.Current`
//! (`GET /api/v0/options`, Administrator only, `Options.Redact()`: `[Secret]` strings become
//! `"*****"`, null stays null) and `ApplicationController.State` (`GET /api/v0/application`,
//! `State.ServerState` booleans plus the `connectionWatchdog` flags). Both decoders are strict:
//! a missing or mistyped field is `Unexpected`, never read as `false`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use aether_net::slskd::account::{Idle, OptionsRead, read_idle, read_options};
use aether_net::slskd::{SlskdApiKey, SlskdUrl};
use axum::Router;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Clone)]
struct Stub {
    seen: Log,
    port: u16,
}

impl Stub {
    fn url(&self) -> SlskdUrl {
        SlskdUrl::parse(&format!("http://127.0.0.1:{}", self.port)).unwrap()
    }
}

async fn stub(status: u16, body: String) -> Stub {
    let seen: Log = Arc::default();
    let log = seen.clone();
    let app = Router::new().fallback(move |method: Method, uri: Uri, headers: HeaderMap| {
        let (log, body) = (log.clone(), body.clone());
        async move {
            let key = headers
                .get("x-api-key")
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            log.lock()
                .unwrap()
                .push((method.to_string(), uri.to_string(), key));
            let r: Response = (
                StatusCode::from_u16(status).unwrap(),
                [
                    (header::CONTENT_TYPE, "application/json"),
                    (header::LOCATION, "http://127.0.0.1:9/elsewhere"),
                ],
                body,
            )
                .into_response();
            r
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { seen, port }
}

/// Every request seen: method, path, API key.
type Log = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

const T: Duration = Duration::from_secs(5);

fn key() -> SlskdApiKey {
    SlskdApiKey::new("admin-key-0123456789").unwrap()
}

/// A redacted 0.26.2 `Options` (abridged; unrelated sections kept to show they are ignored).
fn options(username: Value, password: Value) -> Value {
    json!({
        "debug": false,
        "remoteConfiguration": false,
        "flags": { "noConnect": true, "noConfigWatch": false, "noShareScan": true },
        "soulseek": { "address": "vps.slsknet.org", "port": 2271, "username": username,
            "password": password, "description": "x", "listenPort": 50300 },
        "web": { "authentication": { "apiKeys": { "aether": { "key": "*****", "role": "administrator" } } } },
        "shares": { "directories": [] }
    })
}

#[tokio::test]
async fn effective_options_name_the_account_and_never_need_the_password() {
    let s = stub(200, options(json!("me"), json!("*****")).to_string()).await;
    let OptionsRead::Options(got) = read_options(&s.url(), Some(&key()), false, T).await else {
        panic!("not options")
    };
    assert!(!got.debug && !got.no_config_watch);
    assert_eq!(got.username.as_deref(), Some("me"));
    assert!(got.has_password);
    let seen = s.seen.lock().unwrap().clone();
    assert_eq!(
        seen,
        [(
            "GET".to_string(),
            "/api/v0/options".to_string(),
            Some("admin-key-0123456789".to_string())
        )]
    );

    let s = stub(200, options(Value::Null, Value::Null).to_string()).await;
    let OptionsRead::Options(got) = read_options(&s.url(), Some(&key()), false, T).await else {
        panic!("not options")
    };
    assert_eq!(got.username, None);
    assert!(!got.has_password);

    let mut v = options(json!("me"), json!("*****"));
    v["debug"] = json!(true);
    v["flags"]["noConfigWatch"] = json!(true);
    let s = stub(200, v.to_string()).await;
    let OptionsRead::Options(got) = read_options(&s.url(), Some(&key()), false, T).await else {
        panic!("not options")
    };
    assert!(got.debug && got.no_config_watch);
}

#[tokio::test]
async fn options_with_missing_or_mistyped_safety_fields_are_unexpected() {
    let base = options(json!("me"), json!("*****"));
    let mut cases = Vec::new();
    for (path, value) in [
        ("/debug", None),
        ("/debug", Some(json!("false"))),
        ("/flags/noConfigWatch", None),
        ("/flags/noConfigWatch", Some(json!(0))),
        ("/soulseek/username", Some(json!(5))),
        ("/soulseek/password", Some(json!(true))),
        ("/soulseek/username", Some(json!("a\nb"))),
        ("/soulseek/username", Some(json!("u".repeat(256)))),
    ] {
        let mut v = base.clone();
        let (parent, leaf) = path.rsplit_once('/').unwrap();
        let obj = v.pointer_mut(parent).unwrap().as_object_mut().unwrap();
        match value {
            Some(x) => obj.insert(leaf.to_string(), x),
            None => obj.remove(leaf),
        };
        cases.push(v.to_string());
    }
    let mut no_soulseek = base.clone();
    no_soulseek.as_object_mut().unwrap().remove("soulseek");
    cases.push(no_soulseek.to_string());
    cases.push("[]".into());
    cases.push("not json".into());
    for body in cases {
        let s = stub(200, body.clone()).await;
        let got = read_options(&s.url(), Some(&key()), false, T).await;
        assert!(matches!(got, OptionsRead::Unexpected), "{body}: {got:?}");
    }
}

#[tokio::test]
async fn options_refusals_and_other_answers_are_classified_without_following() {
    for (status, want) in [
        (403, "forbidden"),
        (401, "rejected"),
        (500, "unexpected"),
        (302, "unexpected"),
        (307, "unexpected"),
    ] {
        let s = stub(status, options(json!("me"), json!("*****")).to_string()).await;
        let got = read_options(&s.url(), Some(&key()), false, T).await;
        let name = match got {
            OptionsRead::Forbidden => "forbidden",
            OptionsRead::Rejected => "rejected",
            OptionsRead::Unexpected => "unexpected",
            _ => "other",
        };
        assert_eq!(name, want, "{status}");
        assert_eq!(
            s.seen.lock().unwrap().len(),
            1,
            "{status}: one request, no redirect"
        );
    }
    let s = stub(200, format!("{{\"pad\": \"{}\"}}", "a".repeat(600 * 1024))).await;
    assert!(matches!(
        read_options(&s.url(), Some(&key()), false, T).await,
        OptionsRead::Unexpected
    ));
    let real = SlskdUrl::parse("http://203.0.113.7:5030").unwrap();
    assert!(matches!(
        read_options(&real, Some(&key()), true, T).await,
        OptionsRead::Refused
    ));
    assert!(matches!(
        read_idle(&real, Some(&key()), true, T).await,
        Idle::Refused
    ));
}

fn app(flags: &str, connected: bool, watchdog: bool, attempting: bool) -> Value {
    json!({
        "pendingReconnect": false,
        "server": { "address": "vps.slsknet.org:2271", "state": flags,
            "isConnected": connected, "isConnecting": false, "isLoggedIn": false,
            "isLoggingIn": false, "isTransitioning": false },
        "connectionWatchdog": { "isEnabled": watchdog, "isAttemptingConnection": attempting,
            "isAwaitingVpn": false, "nextAttemptAt": null },
        "user": { "username": null }
    })
}

#[tokio::test]
async fn only_a_fully_disconnected_engine_without_a_watchdog_is_idle() {
    let s = stub(200, app("Disconnected", false, false, false).to_string()).await;
    assert!(matches!(
        read_idle(&s.url(), Some(&key()), false, T).await,
        Idle::Idle
    ));
    assert_eq!(s.seen.lock().unwrap()[0].1, "/api/v0/application");

    let mut busy = vec![
        app("Disconnected", false, true, false),
        app("Disconnected", false, false, true),
        app("Disconnected", true, false, false),
        app("Connected", true, false, false),
        app("Disconnecting", false, false, false),
        app("Disconnected, Disconnecting", false, false, false),
        app("Connecting", false, false, false),
        app("Connected, LoggedIn", true, false, false),
    ];
    for flag in [
        "isConnecting",
        "isLoggedIn",
        "isLoggingIn",
        "isTransitioning",
    ] {
        let mut v = app("Disconnected", false, false, false);
        v["server"][flag] = json!(true);
        busy.push(v);
    }
    for v in busy {
        let s = stub(200, v.to_string()).await;
        let got = read_idle(&s.url(), Some(&key()), false, T).await;
        assert!(matches!(got, Idle::Busy), "{v}: {got:?}");
    }
}

#[tokio::test]
async fn an_incomplete_state_is_never_taken_for_idle() {
    let mut cases = Vec::new();
    for ptr in [
        "/server/isConnected",
        "/server/isConnecting",
        "/server/isLoggedIn",
        "/server/isLoggingIn",
        "/server/state",
        "/connectionWatchdog/isEnabled",
        "/connectionWatchdog/isAttemptingConnection",
    ] {
        let (parent, leaf) = ptr.rsplit_once('/').unwrap();
        for value in [None, Some(json!("false")), Some(Value::Null)] {
            let mut v = app("Disconnected", false, false, false);
            let obj = v.pointer_mut(parent).unwrap().as_object_mut().unwrap();
            match value {
                Some(x) => obj.insert(leaf.to_string(), x),
                None => obj.remove(leaf),
            };
            cases.push(v);
        }
    }
    let mut v = app("", false, false, false);
    v["server"]["state"] = json!("");
    cases.push(v);
    cases.push(app("Bogus", false, false, false));
    let mut v = app("Disconnected", false, false, false);
    v.as_object_mut().unwrap().remove("connectionWatchdog");
    cases.push(v);
    let mut v = app("Disconnected", false, false, false);
    v.as_object_mut().unwrap().remove("server");
    cases.push(v);
    for v in cases {
        let s = stub(200, v.to_string()).await;
        let got = read_idle(&s.url(), Some(&key()), false, T).await;
        assert!(matches!(got, Idle::Unexpected), "{v}: {got:?}");
    }
    for (status, want) in [(401, "rejected"), (403, "rejected"), (500, "unexpected")] {
        let s = stub(status, "{}".into()).await;
        let got = read_idle(&s.url(), Some(&key()), false, T).await;
        let name = match got {
            Idle::Rejected => "rejected",
            Idle::Unexpected => "unexpected",
            _ => "other",
        };
        assert_eq!(name, want, "{status}");
    }
}
