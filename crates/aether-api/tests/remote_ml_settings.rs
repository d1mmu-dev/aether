//! Remote machine-learning URLs in Settings (M12, D-395): validated and normalised, checked on
//! save, an unusable server shown with its error and raised as an admin alert until it goes.
mod common;

use aether_db::PgPool;
use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn listed_servers_are_checked_shown_and_alerted(pool: PgPool) {
    let state = common::state(pool);
    // One identification context for the whole test, as the server process has.
    let state = state.clone().with_ident(state.ident_ctx());
    let (_, token) = common::user_with_token(&state, "root").await;
    let server = TestServer::new(aether_api::router(state.clone())).unwrap();
    let save = |urls: Value| {
        let (server, token) = (&server, token.clone());
        async move {
            server
                .post("/api/system-settings")
                .authorization_bearer(&token)
                .json(&json!({ "machineLearningUrls": urls }))
                .await
        }
    };
    let show = || async {
        server
            .get("/api/system-settings")
            .authorization_bearer(&token)
            .await
            .json::<Value>()
    };
    for bad in [
        json!(["ftp://gpu"]),
        json!("http://gpu"),
        json!([1]),
        json!(["gpu:3033"]),
    ] {
        save(bad).await.assert_status(StatusCode::BAD_REQUEST);
    }
    assert_eq!(show().await["machineLearningUrls"], json!([]));

    // Nothing listens on port 9 of localhost: the check fails fast.
    save(json!([" http://127.0.0.1:9/ ", "http://127.0.0.1:9"]))
        .await
        .assert_status_ok();
    let settings = show().await;
    assert_eq!(
        settings["machineLearningUrls"],
        json!(["http://127.0.0.1:9"])
    );
    let servers = settings["machineLearningServers"].as_array().unwrap();
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0]["health"], "error");
    assert_eq!(servers[0]["error"], "cannot connect");

    aether_api::alerts::check(&state).await;
    let tray: Vec<Value> = server
        .get("/api/notifications")
        .authorization_bearer(&token)
        .await
        .json();
    let alert = tray
        .iter()
        .find(|n| n["groupKey"] == "remote-ml:http://127.0.0.1:9")
        .expect("an alert for the server");
    assert_eq!(alert["metadata"]["remoteMl"], "http://127.0.0.1:9");

    // The optional key: checked, stored encrypted, never returned.
    let key = |v: Value| {
        let (server, token) = (&server, token.clone());
        async move {
            server
                .post("/api/system-settings")
                .authorization_bearer(&token)
                .json(&json!({ "machineLearningApiKey": v }))
                .await
        }
    };
    key(json!("short"))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    key(json!("has a space in it 0123"))
        .await
        .assert_status(StatusCode::BAD_REQUEST);
    key(json!("ml-key-0123456789abcdef"))
        .await
        .assert_status_ok();
    let settings = show().await;
    assert_eq!(settings["hasMachineLearningApiKey"], true);
    assert_eq!(settings["machineLearningApiKey"], "");
    assert!(!settings.to_string().contains("ml-key-0123456789abcdef"));
    key(json!("")).await.assert_status_ok();
    assert_eq!(
        show().await["hasMachineLearningApiKey"],
        true,
        "blank keeps the key"
    );
    key(Value::Null).await.assert_status_ok();
    assert_eq!(
        show().await["hasMachineLearningApiKey"],
        false,
        "null clears it"
    );

    save(json!([])).await.assert_status_ok();
    assert_eq!(show().await["machineLearningServers"], json!([]));
    aether_api::alerts::check(&state).await;
    let tray: Vec<Value> = server
        .get("/api/notifications")
        .authorization_bearer(&token)
        .await
        .json();
    assert!(
        tray.iter()
            .all(|n| n["groupKey"] != "remote-ml:http://127.0.0.1:9"),
        "the alert goes with the server: {tray:?}"
    );
}

/// Security review TM-007: the ML key belongs to the servers it was saved for. Adding a server
/// without a fresh key drops it; saving both together keeps it; re-saving the same list keeps it.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn a_new_server_address_drops_the_stored_key(pool: PgPool) {
    let state = common::state(pool);
    let state = state.clone().with_ident(state.ident_ctx());
    let (_, token) = common::user_with_token(&state, "root").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let key = "k".repeat(32);
    let save = |body: Value| {
        let (server, token) = (&server, token.clone());
        async move {
            server
                .post("/api/system-settings")
                .authorization_bearer(&token)
                .json(&body)
                .await
                .assert_status_ok();
        }
    };
    let has_key = || async {
        server
            .get("/api/system-settings")
            .authorization_bearer(&token)
            .await
            .json::<Value>()["hasMachineLearningApiKey"]
            .clone()
    };
    save(json!({ "machineLearningUrls": ["http://127.0.0.1:9"], "machineLearningApiKey": key }))
        .await;
    assert_eq!(has_key().await, true);
    save(json!({ "machineLearningUrls": ["http://127.0.0.1:9"] })).await;
    assert_eq!(has_key().await, true);
    save(json!({ "machineLearningUrls": ["http://127.0.0.1:9", "http://127.0.0.1:10"] })).await;
    assert_eq!(has_key().await, false);
}
