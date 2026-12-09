//! Notifications (M8, D-393).
mod common;

use aether_db::PgPool;
use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};

async fn setup(pool: PgPool) -> (TestServer, String, aether_db::users::User) {
    let state = common::state(pool);
    let (user, token) = common::user_with_token(&state, "ana").await;
    (
        TestServer::new(aether_api::router(state)).unwrap(),
        token,
        user,
    )
}

async fn tray(server: &TestServer, token: &str) -> Vec<Value> {
    server
        .get("/api/notifications")
        .authorization_bearer(token)
        .await
        .json::<Vec<Value>>()
}

async fn unread(server: &TestServer, token: &str) -> i64 {
    server
        .get("/api/notifications/unread-count")
        .authorization_bearer(token)
        .await
        .json::<Value>()["count"]
        .as_i64()
        .unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn browser_alerts_are_kept_per_key_read_and_cleared(pool: PgPool) {
    let (server, token, _) = setup(pool).await;
    let post = |body: Value| {
        let (server, token) = (&server, token.clone());
        async move {
            server
                .post("/api/notifications")
                .authorization_bearer(&token)
                .json(&body)
                .await
        }
    };
    let res =
        post(json!({ "type": "error", "title": "Playback failed", "href": "/album/x" })).await;
    res.assert_status(StatusCode::CREATED);
    let first: Value = res.json();
    assert_eq!(first["groupKey"], "client:Playback failed");
    assert_eq!(first["metadata"]["href"], "/album/x");
    // The same key again: one row, unread again.
    post(json!({ "type": "error", "title": "Playback failed" }))
        .await
        .assert_status(StatusCode::CREATED);
    post(json!({ "type": "system", "title": "Saved", "groupKey": "save" }))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(tray(&server, &token).await.len(), 2);
    assert_eq!(unread(&server, &token).await, 2);

    for bad in [
        json!({ "type": "download_complete", "title": "x" }),
        json!({ "type": "error", "title": "  " }),
        json!({ "type": "error", "title": "x", "href": "//evil.example" }),
        json!({ "type": "error", "title": "x", "href": "https://evil.example" }),
        json!({ "type": "error", "title": "x".repeat(121) }),
    ] {
        post(bad).await.assert_status(StatusCode::BAD_REQUEST);
    }

    let id = tray(&server, &token).await[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    server
        .post(&format!("/api/notifications/{id}/read"))
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    assert_eq!(unread(&server, &token).await, 1);
    server
        .post("/api/notifications/read-all")
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    assert_eq!(unread(&server, &token).await, 0);
    server
        .post(&format!("/api/notifications/{id}/clear"))
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    assert_eq!(tray(&server, &token).await.len(), 1);
    server
        .post("/api/notifications/clear-all")
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    assert!(tray(&server, &token).await.is_empty());
    // An unknown id changes nothing and is not an error, as upstream.
    server
        .post("/api/notifications/nope/read")
        .authorization_bearer(&token)
        .await
        .assert_status_ok();
    server
        .get("/api/notifications")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn another_profile_never_sees_or_changes_my_alerts(pool: PgPool) {
    let state = common::state(pool);
    let (_, ana) = common::user_with_token(&state, "ana").await;
    let (_, bob) = common::user_with_token(&state, "bob").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let mine: Value = server
        .post("/api/notifications")
        .authorization_bearer(&ana)
        .json(&json!({ "type": "system", "title": "Mine" }))
        .await
        .json();
    let id = mine["id"].as_str().unwrap();
    assert!(tray(&server, &bob).await.is_empty());
    server
        .post(&format!("/api/notifications/{id}/clear"))
        .authorization_bearer(&bob)
        .await
        .assert_status_ok();
    server
        .post("/api/notifications/read-all")
        .authorization_bearer(&bob)
        .await
        .assert_status_ok();
    assert_eq!(tray(&server, &ana).await.len(), 1);
    assert_eq!(unread(&server, &ana).await, 1);
}

/// A finished Soulseek download reports itself: one alert per album, counting its files.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn finished_downloads_report_once_per_album(pool: PgPool) {
    let (server, token, user) = setup(pool.clone()).await;
    let insert = |n: i32, state: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO slskd_downloads (id, profile_id, batch_id, slskd_origin, slskd_generation,
                     remote_username, remote_filename, expected_size, max_bytes, dest_rel, state,
                     remote_transfer_id)
                 VALUES (gen_random_uuid(), $1, gen_random_uuid(), 'http://slskd:5030', 1, 'peer',
                         $2, 100, 100, $3, $4, gen_random_uuid()) RETURNING id",
            )
            .bind(user.id)
            .bind(format!("music\\{n}.flac"))
            .bind(format!("Artist/Album/{n}.flac"))
            .bind(state)
            .fetch_one(&pool)
            .await
            .map(|r: sqlx::postgres::PgRow| sqlx::Row::get::<uuid::Uuid, _>(&r, 0))
            .unwrap()
        }
    };
    let finish = |id: uuid::Uuid, state: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE slskd_downloads SET state = $2, finished_at = now(),
                     failure_reason = CASE WHEN $2 = 'failed' THEN 'timed_out' END,
                     receipt_bytes = CASE WHEN $2 = 'published' THEN 100 END,
                     receipt_sha256 = CASE WHEN $2 = 'published' THEN sha256('x') END
                 WHERE id = $1",
            )
            .bind(id)
            .bind(state)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    for n in 1..=3 {
        let id = insert(n, "publishing").await;
        finish(id, "published").await;
    }
    let id = insert(4, "remote_active").await;
    finish(id, "failed").await;

    let rows = tray(&server, &token).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    let done = rows
        .iter()
        .find(|r| r["type"] == "download_complete")
        .unwrap();
    assert_eq!(
        done["message"],
        "Album by Artist: 3 files added to your library"
    );
    assert_eq!(done["metadata"]["files"], 3);
    let failed = rows
        .iter()
        .find(|r| r["type"] == "download_failed")
        .unwrap();
    assert_eq!(
        failed["message"],
        "Album by Artist: 1 file could not be downloaded (timed out)"
    );
    assert_eq!(unread(&server, &token).await, 2);
}

/// Admin alerts (D-393): raised once while the cause lasts, removed with it.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn admin_alerts_follow_their_cause(pool: PgPool) {
    let state = common::state(pool.clone());
    let (admin, admin_token) = common::user_with_token(&state, "root").await;
    let (_, member) = common::user_with_token(&state, "ana").await;
    assert_eq!(admin.role, "admin");
    let server = TestServer::new(aether_api::router(state.clone())).unwrap();
    // A secret sealed with another key cannot be read.
    sqlx::query("INSERT INTO settings_kv (key, secret_enc) VALUES ('fanartApiKey', '\\x0102')")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO podcasts (id, feed_url, title, refresh_error) VALUES (gen_random_uuid(), 'http://x/f', 'P', 'down')")
        .execute(&pool)
        .await
        .unwrap();
    aether_api::alerts::check(&state).await;
    aether_api::alerts::check(&state).await;
    let rows = tray(&server, &admin_token).await;
    let titles: Vec<&str> = rows.iter().map(|r| r["title"].as_str().unwrap()).collect();
    assert_eq!(rows.len(), 2, "{titles:?}");
    assert!(titles.contains(&"Enrichment failures"));
    assert!(titles.contains(&"The fanart.tv API key cannot be read"));
    let failures = rows
        .iter()
        .find(|r| r["title"] == "Enrichment failures")
        .unwrap();
    assert_eq!(
        failures["message"],
        "1 item could not be enriched: 1 podcast."
    );
    assert!(
        tray(&server, &member).await.is_empty(),
        "members get no admin alerts"
    );

    sqlx::query("UPDATE podcasts SET refresh_error = NULL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM settings_kv WHERE key = 'fanartApiKey'")
        .execute(&pool)
        .await
        .unwrap();
    aether_api::alerts::check(&state).await;
    assert!(
        tray(&server, &admin_token).await.is_empty(),
        "both causes are gone"
    );
}
