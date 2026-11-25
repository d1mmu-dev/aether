//! M7 Task 4D: guarded admin download routes over the durable request/queue boundary.
//! No slskd is contacted here (enqueue only writes the request and its queue job).

mod common;

use aether_api::AppState;
use aether_core::profile::ProfileKind;
use aether_db::PgPool;
use aether_db::profiles::{self, NewProfile};
use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};
use uuid::Uuid;

const URL: &str = "http://127.0.0.1:9";

fn body() -> Value {
    json!({
        "username": "peer-a",
        "filename": "Music\\Artist\\Album\\01 - Song.flac",
        "size": 30000,
        "artist": "Artist",
        "album": "Album",
    })
}

/// Server, admin token, member token.
async fn setup(pool: PgPool, workers: bool, configured: bool) -> (TestServer, String, String) {
    let state: AppState = common::state(pool.clone()).with_slskd_downloads(workers);
    let (_, admin) = common::user_with_token(&state, "ana").await;
    let (_, member) = common::user_with_token(&state, "ben").await;
    let server = TestServer::new(aether_api::router(state)).unwrap();
    if configured {
        let res = server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "soulseekEnabled": true, "slskdUrl": URL }))
            .await;
        assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    }
    (server, admin, member)
}

async fn post(server: &TestServer, token: &str, body: &Value) -> axum_test::TestResponse {
    server
        .post("/api/soulseek/downloads")
        .authorization_bearer(token)
        .json(body)
        .await
}

async fn counts(pool: &PgPool) -> (i64, i64) {
    let rows = sqlx::query_scalar("SELECT count(*) FROM slskd_downloads")
        .fetch_one(pool)
        .await
        .unwrap();
    let jobs = sqlx::query_scalar("SELECT count(*) FROM jobs WHERE queue='slskd_download'")
        .fetch_one(pool)
        .await
        .unwrap();
    (rows, jobs)
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn without_a_registered_worker_nothing_is_accepted_or_advertised(pool: PgPool) {
    let (server, admin, _) = setup(pool.clone(), false, true).await;
    let res = post(&server, &admin, &body()).await;
    assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(counts(&pool).await, (0, 0));
    assert_eq!(capability(&server, &admin).await, (false, false));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn slskd_must_be_enabled_and_configured(pool: PgPool) {
    let (server, admin, _) = setup(pool.clone(), true, false).await;
    assert_eq!(
        post(&server, &admin, &body()).await.status_code(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(counts(&pool).await, (0, 0));
    assert_eq!(capability(&server, &admin).await, (false, false));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_admin_can_enqueue_and_only_the_admin_sees_the_soulseek_capability(pool: PgPool) {
    let (server, admin, member) = setup(pool.clone(), true, true).await;
    let res = post(&server, &member, &body()).await;
    assert_eq!(res.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(counts(&pool).await, (0, 0));
    // The general flag stays false: no other acquisition route exists (D-304).
    assert_eq!(capability(&server, &admin).await, (false, true));
    assert_eq!(capability(&server, &member).await, (false, false));
}

/// `(canAcquire, canAcquireSoulseek)` as `token` sees them.
async fn capability(server: &TestServer, token: &str) -> (bool, bool) {
    let res = server
        .get("/api/system-settings/public-config")
        .authorization_bearer(token)
        .await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    let v: Value = res.json();
    assert_eq!(v.as_object().unwrap().len(), 3, "{v}");
    (
        v["canAcquire"].as_bool().unwrap(),
        v["canAcquireSoulseek"].as_bool().unwrap(),
    )
}

/// An access token for a new `kind` profile of `user`.
async fn sibling_token(
    state: &AppState,
    user: &aether_db::users::User,
    kind: ProfileKind,
) -> String {
    let profile = profiles::create(
        &state.pool,
        user.account(),
        NewProfile {
            name: format!("{kind:?}"),
            kind,
            avatar: None,
        },
    )
    .await
    .unwrap()
    .unwrap();
    state.jwt.issue_access(
        user.account(),
        profile.id,
        &user.username,
        &user.role,
        user.token_version,
    )
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn soulseek_capability_matrix_of_role_profile_worker_and_configuration(pool: PgPool) {
    let base = common::state(pool.clone());
    let (ana, admin) = common::user_with_token(&base, "ana").await;
    let (_, member) = common::user_with_token(&base, "ben").await;
    let standard = sibling_token(&base, &ana, ProfileKind::Standard).await;
    let kids = sibling_token(&base, &ana, ProfileKind::Kids).await;
    let with_worker =
        TestServer::new(aether_api::router(base.clone().with_slskd_downloads(true))).unwrap();
    let without = TestServer::new(aether_api::router(base.with_slskd_downloads(false))).unwrap();
    let tokens = [admin.clone(), member, standard, kids];
    // Unconfigured, an address without the switch, the switch without an address, both, then off.
    for (settings, admin_sees) in [
        (None, false),
        (
            Some(json!({ "soulseekEnabled": false, "slskdUrl": URL })),
            false,
        ),
        (
            Some(json!({ "soulseekEnabled": true, "slskdUrl": "" })),
            false,
        ),
        (
            Some(json!({ "soulseekEnabled": true, "slskdUrl": URL })),
            true,
        ),
        (Some(json!({ "soulseekEnabled": false })), false),
    ] {
        if let Some(value) = &settings {
            let res = with_worker
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(value)
                .await;
            assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
        }
        for (i, token) in tokens.iter().enumerate() {
            let want = admin_sees && i == 0;
            assert_eq!(
                capability(&with_worker, token).await,
                (false, want),
                "worker, token {i}, {settings:?}"
            );
            assert_eq!(
                capability(&without, token).await,
                (false, false),
                "no worker, token {i}, {settings:?}"
            );
        }
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn enqueue_is_idempotent_and_binds_one_job(pool: PgPool) {
    let (server, admin, _) = setup(pool.clone(), true, true).await;
    let first = post(&server, &admin, &body()).await;
    assert_eq!(first.status_code(), StatusCode::CREATED, "{}", first.text());
    let id = first.json::<Value>()["id"].as_str().unwrap().to_string();
    let again = post(&server, &admin, &body()).await;
    assert_eq!(again.status_code(), StatusCode::OK);
    assert_eq!(again.json::<Value>()["id"], json!(id));
    assert_eq!(counts(&pool).await, (1, 1));
    let dest: String = sqlx::query_scalar("SELECT dest_rel FROM slskd_downloads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(dest, "Artist/Album/01 - Song.flac");
    // Same destination for a different remote file is a conflict, not a second request.
    let mut other = body();
    other["username"] = json!("peer-b");
    assert_eq!(
        post(&server, &admin, &other).await.status_code(),
        StatusCode::CONFLICT
    );
    assert_eq!(counts(&pool).await, (1, 1));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn invalid_requests_are_rejected_before_any_write(pool: PgPool) {
    let (server, admin, _) = setup(pool.clone(), true, true).await;
    for (field, value) in [
        ("artist", json!("AC/DC")),
        ("album", json!("..")),
        ("artist", json!("")),
        ("filename", json!("Music\\Artist\\notes.txt")),
        ("filename", json!("Music\\Artist\\..")),
        ("size", json!(0)),
        ("size", json!(-5)),
        ("size", json!(5_000_000_000u64)),
        ("username", json!("  ")),
        ("size", json!("big")),
    ] {
        let mut bad = body();
        bad[field] = value.clone();
        let res = post(&server, &admin, &bad).await;
        assert_eq!(
            res.status_code(),
            StatusCode::BAD_REQUEST,
            "{field}={value}: {}",
            res.text()
        );
    }
    assert_eq!(counts(&pool).await, (0, 0));
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn status_and_cancel_follow_the_request(pool: PgPool) {
    let (server, admin, member) = setup(pool.clone(), true, true).await;
    let id = post(&server, &admin, &body()).await.json::<Value>()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let url = format!("/api/soulseek/downloads/{id}");
    let status = server.get(&url).authorization_bearer(&admin).await;
    assert_eq!(status.status_code(), StatusCode::OK);
    let view: Value = status.json();
    assert_eq!(view["state"], json!("requested"));
    assert_eq!(view["cancelRequested"], json!(false));
    assert!(view.get("slskdOrigin").is_none() && view.get("remoteUsername").is_none());
    assert_eq!(
        server
            .get(&url)
            .authorization_bearer(&member)
            .await
            .status_code(),
        StatusCode::FORBIDDEN
    );
    let missing = format!("/api/soulseek/downloads/{}", Uuid::now_v7());
    assert_eq!(
        server
            .get(&missing)
            .authorization_bearer(&admin)
            .await
            .status_code(),
        StatusCode::NOT_FOUND
    );
    let cancel = server.delete(&url).authorization_bearer(&admin).await;
    assert_eq!(cancel.status_code(), StatusCode::OK, "{}", cancel.text());
    assert_eq!(cancel.json::<Value>()["state"], json!("cancelled"));
    assert_eq!(
        server
            .delete(&url)
            .authorization_bearer(&admin)
            .await
            .status_code(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        server
            .delete(&missing)
            .authorization_bearer(&admin)
            .await
            .status_code(),
        StatusCode::NOT_FOUND
    );
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn reconcile_only_settles_a_waiting_request_without_inventing_a_publication(pool: PgPool) {
    let (server, admin, member) = setup(pool.clone(), true, true).await;
    let id = post(&server, &admin, &body()).await.json::<Value>()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let url = format!("/api/soulseek/downloads/{id}/reconcile");
    let resolve = |token: String, value: Value| {
        let (server, url) = (&server, url.clone());
        async move {
            server
                .post(&url)
                .authorization_bearer(&token)
                .json(&json!({ "resolution": value }))
                .await
        }
    };
    // Not waiting for reconciliation yet.
    assert_eq!(
        resolve(admin.clone(), json!("failed")).await.status_code(),
        StatusCode::CONFLICT
    );
    sqlx::query("UPDATE slskd_downloads SET state='enqueue_sent'")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE slskd_downloads SET state='needs_reconcile', reconcile_reason='remote_unknown'",
    )
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        resolve(member, json!("failed")).await.status_code(),
        StatusCode::FORBIDDEN
    );
    // Publication evidence is not verifiable here: never accepted as a resolution.
    for bad in [json!("published"), json!("nope"), json!(null)] {
        assert_eq!(
            resolve(admin.clone(), bad).await.status_code(),
            StatusCode::BAD_REQUEST
        );
    }
    let ok = resolve(admin.clone(), json!("failed")).await;
    assert_eq!(ok.status_code(), StatusCode::OK, "{}", ok.text());
    let state: String = sqlx::query_scalar("SELECT state FROM slskd_downloads")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(state, "failed");
    assert_eq!(
        resolve(admin, json!("cancelled")).await.status_code(),
        StatusCode::CONFLICT
    );
}

fn file(n: u32) -> Value {
    let mut b = body();
    b["filename"] = json!(format!("Music\\Artist\\Album\\{n:02} - Song.flac"));
    b
}

async fn list(server: &TestServer, token: &str, query: &str) -> axum_test::TestResponse {
    server
        .get(&format!("/api/soulseek/downloads{query}"))
        .authorization_bearer(token)
        .await
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn recent_downloads_are_the_owners_newest_first_and_bounded(pool: PgPool) {
    let state: AppState = common::state(pool.clone()).with_slskd_downloads(true);
    let (ana, admin) = common::user_with_token(&state, "ana").await;
    let (ben, member) = common::user_with_token(&state, "ben").await;
    let standard = sibling_token(&state, &ana, ProfileKind::Standard).await;
    let cipher = state.cipher.clone();
    let server = TestServer::new(aether_api::router(state)).unwrap();
    let res = server
        .post("/api/system-settings")
        .authorization_bearer(&admin)
        .json(&json!({ "soulseekEnabled": true, "slskdUrl": URL }))
        .await;
    assert_eq!(res.status_code(), StatusCode::OK);

    // Empty at first, with the same shape.
    let res = list(&server, &admin, "").await;
    assert_eq!(res.status_code(), StatusCode::OK, "{}", res.text());
    assert_eq!(res.json::<Value>(), json!({ "downloads": [] }));

    let mut ids = Vec::new();
    for n in 1..=3 {
        let res = post(&server, &admin, &file(n)).await;
        assert_eq!(res.status_code(), StatusCode::CREATED, "{}", res.text());
        ids.push(res.json::<Value>()["id"].as_str().unwrap().to_string());
    }
    // Another account's request (written below the routes) is never listed.
    let live = aether_db::settings_kv::slskd_connection(&pool, &cipher)
        .await
        .unwrap();
    let foreign = aether_db::slskd_downloads::NewDownload::new(
        ben.main_profile(),
        live.url.as_deref().unwrap(),
        live.generation,
        "peer-z",
        "Music\\Other\\Album\\09 - Else.flac",
        10,
        10,
        aether_db::slskd_downloads::DestRel::parse("Other/Album/09 - Else.flac").unwrap(),
    )
    .unwrap();
    aether_library::slskd::enqueue(&pool, &foreign)
        .await
        .unwrap();
    assert_eq!(counts(&pool).await, (4, 4));

    let all: Value = list(&server, &admin, "").await.json();
    let got: Vec<&str> = all["downloads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(got, [ids[2].as_str(), ids[1].as_str(), ids[0].as_str()]);
    // The same fields as one request's status, nothing about the peer.
    let one: Value = server
        .get(&format!("/api/soulseek/downloads/{}", ids[2]))
        .authorization_bearer(&admin)
        .await
        .json();
    assert_eq!(all["downloads"][0], one);
    assert_eq!(one["destination"], json!("Artist/Album/03 - Song.flac"));
    assert!(!all.to_string().contains("peer-"));

    let two: Value = list(&server, &admin, "?limit=2").await.json();
    assert_eq!(two["downloads"].as_array().unwrap().len(), 2);
    assert_eq!(two["downloads"][0]["id"], json!(ids[2]));
    assert_eq!(
        list(&server, &admin, "?limit=50").await.status_code(),
        StatusCode::OK
    );
    for bad in ["?limit=0", "?limit=51", "?limit=x", "?limit=-1"] {
        assert_eq!(
            list(&server, &admin, bad).await.status_code(),
            StatusCode::BAD_REQUEST,
            "{bad}"
        );
    }
    for token in [&member, &standard] {
        assert_eq!(
            list(&server, token, "").await.status_code(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        server.get("/api/soulseek/downloads").await.status_code(),
        StatusCode::UNAUTHORIZED
    );
}
