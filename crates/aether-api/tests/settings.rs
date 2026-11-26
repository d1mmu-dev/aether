mod common;

use aether_db::PgPool;
use serde_json::{Value, json};

const KEYS: [&str; 8] = [
    "userId",
    "playbackQuality",
    "wifiOnly",
    "offlineEnabled",
    "maxCacheSizeMb",
    "shareLiveListening",
    "hasListenbrainzToken",
    "liveSharingAvailable",
];

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn requires_auth(pool: PgPool) {
    let server = axum_test::TestServer::new(aether_api::router(common::state(pool))).unwrap();
    server
        .get("/api/settings")
        .await
        .assert_status_unauthorized();
    server
        .post("/api/settings")
        .json(&json!({}))
        .await
        .assert_status_unauthorized();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn get_defaults_without_row_and_without_writing(pool: PgPool) {
    let state = common::state(pool.clone());
    let (user, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    let body: Value = server
        .get("/api/settings")
        .authorization_bearer(&token)
        .await
        .json();
    for k in KEYS {
        assert!(body.get(k).is_some(), "missing {k}");
    }
    assert_eq!(body["userId"], user.id.to_string());
    assert_eq!(body["playbackQuality"], "original");
    assert_eq!(body["wifiOnly"], false);
    assert_eq!(body["offlineEnabled"], false);
    assert_eq!(body["maxCacheSizeMb"], 10240);
    assert_eq!(body["shareLiveListening"], true);
    assert_eq!(body["hasListenbrainzToken"], false);
    assert_eq!(body["liveSharingAvailable"], false);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM user_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0, "GET must not write");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn partial_post_keeps_other_fields(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    let first: Value = server
        .post("/api/settings")
        .authorization_bearer(&token)
        .json(&json!({ "playbackQuality": "medium", "wifiOnly": true, "unknown": 1 }))
        .await
        .json();
    assert_eq!(first["playbackQuality"], "medium");
    assert_eq!(first["wifiOnly"], true);
    assert_eq!(first["maxCacheSizeMb"], 10240);
    let second: Value = server
        .post("/api/settings")
        .authorization_bearer(&token)
        .json(&json!({ "maxCacheSizeMb": 0, "shareLiveListening": false }))
        .await
        .json();
    assert_eq!(second["playbackQuality"], "medium");
    assert_eq!(second["wifiOnly"], true);
    assert_eq!(second["maxCacheSizeMb"], 0);
    assert_eq!(second["shareLiveListening"], false);
    let got: Value = server
        .get("/api/settings")
        .authorization_bearer(&token)
        .await
        .json();
    assert_eq!(got, second);
    assert!(got.get("unknown").is_none());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn invalid_bodies_are_400_with_details(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    for bad in [
        json!({ "playbackQuality": "ultra" }),
        json!({ "maxCacheSizeMb": -1 }),
        json!({ "maxCacheSizeMb": 1.5 }),
        json!({ "wifiOnly": "yes" }),
        json!({ "listenbrainzToken": 5 }),
        json!([1]),
    ] {
        let res = server
            .post("/api/settings")
            .authorization_bearer(&token)
            .json(&bad)
            .await;
        res.assert_status_bad_request();
        let body: Value = res.json();
        assert_eq!(body["error"], "Invalid settings", "{bad}");
        assert!(body["details"].as_array().is_some_and(|d| !d.is_empty()));
    }
    // Nothing was stored by the failed posts.
    let got: Value = server
        .get("/api/settings")
        .authorization_bearer(&token)
        .await
        .json();
    assert_eq!(got["playbackQuality"], "original");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn listenbrainz_token_is_ignored_and_not_echoed(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    let res = server
        .post("/api/settings")
        .authorization_bearer(&token)
        .json(&json!({ "listenbrainzToken": "secret-token-123", "wifiOnly": true }))
        .await;
    res.assert_status_ok();
    let text = res.text();
    assert!(!text.contains("secret-token-123"));
    let body: Value = res.json();
    assert_eq!(body["hasListenbrainzToken"], false);
    assert!(body.get("listenbrainzToken").is_none());
    server
        .post("/api/settings")
        .authorization_bearer(&token)
        .json(&json!({ "listenbrainzToken": null }))
        .await
        .assert_status_ok();
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn settings_are_per_user(pool: PgPool) {
    let state = common::state(pool);
    let (_, ana) = common::user_with_token(&state, "ana").await;
    let (_, ben) = common::user_with_token(&state, "ben").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    server
        .post("/api/settings")
        .authorization_bearer(&ana)
        .json(&json!({ "playbackQuality": "low" }))
        .await
        .assert_status_ok();
    let b: Value = server
        .get("/api/settings")
        .authorization_bearer(&ben)
        .await
        .json();
    assert_eq!(b["playbackQuality"], "original");
}

// ---- D-319: the profile's own podcast chart country ----

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn podcast_chart_country_is_the_profiles_own_choice(pool: PgPool) {
    let state = common::state(pool);
    let (_, ana) = common::user_with_token(&state, "ana").await;
    let (_, ben) = common::user_with_token(&state, "ben").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    let get = async |token: &str| -> Value {
        server
            .get("/api/settings")
            .authorization_bearer(token)
            .await
            .json()
    };
    let fresh = get(&ana).await;
    assert_eq!(fresh["podcastChartCountry"], Value::Null);
    assert_eq!(fresh["podcastChartCountryDefault"], "us");
    let saved: Value = server
        .post("/api/settings")
        .authorization_bearer(&ana)
        .json(&json!({ "podcastChartCountry": " PL " }))
        .await
        .json();
    assert_eq!(saved["podcastChartCountry"], "pl");
    assert_eq!(get(&ana).await["podcastChartCountry"], "pl");
    assert_eq!(get(&ben).await["podcastChartCountry"], Value::Null);
    // Another field leaves the choice alone; `null` clears it.
    server
        .post("/api/settings")
        .authorization_bearer(&ana)
        .json(&json!({ "wifiOnly": true }))
        .await
        .assert_status_ok();
    assert_eq!(get(&ana).await["podcastChartCountry"], "pl");
    server
        .post("/api/settings")
        .authorization_bearer(&ana)
        .json(&json!({ "podcastChartCountry": null }))
        .await
        .assert_status_ok();
    assert_eq!(get(&ana).await["podcastChartCountry"], Value::Null);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn podcast_chart_country_must_be_two_letters(pool: PgPool) {
    let state = common::state(pool);
    let (_, ana) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    server
        .post("/api/settings")
        .authorization_bearer(&ana)
        .json(&json!({ "podcastChartCountry": "de" }))
        .await
        .assert_status_ok();
    for bad in [
        json!(""),
        json!("u"),
        json!("usa"),
        json!("1a"),
        json!("ü1"),
        json!("éé"),
        json!(5),
        json!(true),
    ] {
        let res = server
            .post("/api/settings")
            .authorization_bearer(&ana)
            .json(&json!({ "podcastChartCountry": bad, "wifiOnly": true }))
            .await;
        res.assert_status_bad_request();
        let body: Value = res.json();
        assert_eq!(body["error"], "Invalid settings", "{bad}");
        assert_eq!(
            body["details"],
            json!([{
                "path": ["podcastChartCountry"],
                "message": "podcastChartCountry must be null or a two-letter country code"
            }]),
            "{bad}"
        );
    }
    let got: Value = server
        .get("/api/settings")
        .authorization_bearer(&ana)
        .await
        .json();
    assert_eq!(got["podcastChartCountry"], "de");
    assert_eq!(got["wifiOnly"], false, "a rejected body stores nothing");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn cleanup_stale_jobs_is_unrouted(pool: PgPool) {
    let state = common::state(pool);
    let (_, token) = common::user_with_token(&state, "ana").await;
    let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
    server
        .post("/api/settings/cleanup-stale-jobs")
        .authorization_bearer(&token)
        .await
        .assert_status_not_found();
}

// ---- /api/system-settings: the key-value settings (M3a Task 5) ----

mod system {
    use super::common;
    use aether_api::AppState;
    use aether_core::identify::IdentifySwitch;
    use aether_db::PgPool;
    use axum_test::TestServer;
    use serde_json::{Value, json};

    async fn setup(
        pool: PgPool,
        state: impl FnOnce(AppState) -> AppState,
    ) -> (TestServer, AppState, String, String) {
        let state = state(common::state(pool));
        let (_, admin) = common::user_with_token(&state, "ana").await;
        let (_, user) = common::user_with_token(&state, "ben").await;
        let server = TestServer::new(aether_api::router(state.clone())).unwrap();
        (server, state, admin, user)
    }

    async fn get(server: &TestServer, admin: &str) -> Value {
        server
            .get("/api/system-settings")
            .authorization_bearer(admin)
            .await
            .json()
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn get_defaults(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        let body = get(&server, &admin).await;
        assert_eq!(
            body["registrationOpen"], true,
            "the helper opens registration"
        );
        assert_eq!(body["fanartEnabled"], false);
        assert_eq!(body["fanartApiKey"], "");
        assert_eq!(body["hasFanartApiKey"], false);
        assert_eq!(body["acoustidApiKey"], "");
        assert_eq!(body["hasAcoustidApiKey"], false);
        assert_eq!(body["autoEnrichMetadata"], true);
        assert_eq!(body["autoEnrichMetadataLocked"], false);
        assert_eq!(body["enrichmentConcurrency"], 1);
        assert_eq!(body["autotagAutoApply"], "off");
        assert_eq!(body["podcastChartCountry"], "us");
    }

    // ---- M6 Task 17: podcastChartCountry (upstream `systemSettings.ts:113`) ----

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn chart_country_validation(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        // zod's `.trim().toLowerCase()` runs before the regex: normalized and stored.
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "podcastChartCountry": " DE " }))
            .await
            .assert_status_ok();
        assert_eq!(get(&server, &admin).await["podcastChartCountry"], "de");

        for bad in ["deu", "1a", "", "d"] {
            let res = server
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(&json!({ "podcastChartCountry": bad }))
                .await;
            res.assert_status_bad_request();
            res.assert_json(&json!({
                "error": "Invalid settings",
                "details": "podcastChartCountry must be a two-letter country code",
            }));
        }
        for bad in [json!(12), json!(null), json!(["de"])] {
            let res = server
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(&json!({ "podcastChartCountry": bad }))
                .await;
            res.assert_status_bad_request();
        }
        // Rejected posts never changed the stored value.
        assert_eq!(get(&server, &admin).await["podcastChartCountry"], "de");
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn acoustid_key_encrypted_at_rest_never_returned(pool: PgPool) {
        let (server, _, admin, _) = setup(pool.clone(), |s| s).await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "acoustidApiKey": "abc" }))
            .await
            .assert_status_ok();
        let body = get(&server, &admin).await;
        assert_eq!(body["acoustidApiKey"], "");
        assert_eq!(body["hasAcoustidApiKey"], true);
        assert!(!body.to_string().contains("abc"));
        let blob: Vec<u8> =
            sqlx::query_scalar("SELECT secret_enc FROM settings_kv WHERE key = 'acoustidApiKey'")
                .fetch_one(&pool)
                .await
                .unwrap();
        assert!(!blob.windows(3).any(|w| w == b"abc"));
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_empty_string_keeps_secret(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        for body in [
            json!({ "fanartApiKey": "k" }),
            json!({ "fanartApiKey": "" }),
            json!({}),
        ] {
            server
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(&body)
                .await
                .assert_status_ok();
            assert_eq!(get(&server, &admin).await["hasFanartApiKey"], true);
        }
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_null_clears_secret(pool: PgPool) {
        let (server, _, admin, _) = setup(pool.clone(), |s| s).await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "fanartApiKey": "k" }))
            .await
            .assert_status_ok();
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "fanartApiKey": null }))
            .await
            .assert_status_ok();
        assert_eq!(get(&server, &admin).await["hasFanartApiKey"], false);
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM settings_kv")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_trims_secret(pool: PgPool) {
        let (server, state, admin, _) = setup(pool, |s| s).await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "acoustidApiKey": "  abc \n" }))
            .await
            .assert_status_ok();
        let kv = state.settings.get().await.unwrap();
        assert_eq!(kv.acoustid_api_key.as_deref(), Some("abc"));
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_too_long_400(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        let res = server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "fanartApiKey": "x".repeat(201) }))
            .await;
        res.assert_status_bad_request();
        res.assert_json(&json!({"error":"Invalid settings","details":"fanartApiKey is too long"}));
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "fanartApiKey": "x".repeat(200) }))
            .await
            .assert_status_ok();
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_wrong_types_400(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        let cases = [
            (
                json!({"fanartEnabled": "yes"}),
                "fanartEnabled must be a boolean",
            ),
            (
                json!({"autoEnrichMetadata": 1}),
                "autoEnrichMetadata must be a boolean",
            ),
            (
                json!({"enrichmentConcurrency": 0}),
                "enrichmentConcurrency must be a whole number from 1 to 5",
            ),
            (
                json!({"enrichmentConcurrency": 6}),
                "enrichmentConcurrency must be a whole number from 1 to 5",
            ),
            (
                json!({"enrichmentConcurrency": 2.5}),
                "enrichmentConcurrency must be a whole number from 1 to 5",
            ),
            (
                json!({"enrichmentConcurrency": "2"}),
                "enrichmentConcurrency must be a whole number from 1 to 5",
            ),
            (
                json!({"autotagAutoApply": "all"}),
                "autotagAutoApply must be one of off, db, files",
            ),
            (
                json!({"fanartApiKey": 5}),
                "fanartApiKey must be a string or null",
            ),
            (
                json!({"acoustidApiKey": true}),
                "acoustidApiKey must be a string or null",
            ),
        ];
        for (body, detail) in cases {
            let res = server
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(&body)
                .await;
            res.assert_status_bad_request();
            res.assert_json(&json!({"error":"Invalid settings","details":detail}));
        }
        // Nothing from a rejected body is stored.
        let res = server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({"fanartApiKey": "k", "fanartEnabled": "no"}))
            .await;
        res.assert_status_bad_request();
        assert_eq!(get(&server, &admin).await["hasFanartApiKey"], false);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_concurrency_resizes_net(pool: PgPool) {
        use aether_net::{Bases, Net, NetConfig, Source};
        let net = std::sync::Arc::new(Net::new(
            NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
            pool.clone(),
            IdentifySwitch::new(false, true),
        ));
        let (server, _, admin, _) = setup(pool, |s| s.with_net(net.clone())).await;
        assert_eq!(net.concurrency(Source::Wikidata), Some(3));
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "enrichmentConcurrency": 2 }))
            .await
            .assert_status_ok();
        // Scaled, but never above the burst.
        assert_eq!(net.concurrency(Source::Wikidata), Some(5));
        assert_eq!(net.concurrency(Source::MusicBrainz), Some(1));
        assert_eq!(net.concurrency(Source::Deezer), Some(10));
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_unknown_fields_ignored(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "nope": 1, "lastfmApiKey": "x", "enrichmentConcurrency": 3 }))
            .await
            .assert_status_ok();
        let body = get(&server, &admin).await;
        assert_eq!(body["enrichmentConcurrency"], 3);
        assert!(body.get("nope").is_none());
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn post_answers_m1_body(pool: PgPool) {
        let (server, _, admin, _) = setup(pool, |s| s).await;
        let res = server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "acoustidApiKey": "abc", "fanartEnabled": true, "autotagAutoApply": "db" }))
            .await;
        res.assert_json(&json!({ "registrationOpen": true, "libraryRoot": null }));
        let body = get(&server, &admin).await;
        assert_eq!(body["fanartEnabled"], true);
        assert_eq!(body["autotagAutoApply"], "db");
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn non_admin_403(pool: PgPool) {
        let (server, _, _, user) = setup(pool, |s| s).await;
        server
            .get("/api/system-settings")
            .authorization_bearer(&user)
            .await
            .assert_status_forbidden();
        server
            .post("/api/system-settings")
            .authorization_bearer(&user)
            .json(&json!({ "fanartApiKey": "k" }))
            .await
            .assert_status_forbidden();
        server
            .get("/api/system-settings")
            .await
            .assert_status_unauthorized();
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn identify_env_off_locks(pool: PgPool) {
        let (server, state, admin, _) =
            setup(pool, |s| s.with_identify(IdentifySwitch::new(true, true))).await;
        let body = get(&server, &admin).await;
        assert_eq!(body["autoEnrichMetadata"], false);
        assert_eq!(body["autoEnrichMetadataLocked"], true);
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        assert!(
            state.settings.get().await.unwrap().auto_enrich_metadata,
            "stored"
        );
        assert!(!state.identify.enabled());
        assert_eq!(get(&server, &admin).await["autoEnrichMetadata"], false);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn toggle_flips_switch(pool: PgPool) {
        let (server, state, admin, _) = setup(pool, |s| s).await;
        assert!(state.identify.enabled());
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": false }))
            .await
            .assert_status_ok();
        assert!(!state.identify.enabled());
        assert_eq!(get(&server, &admin).await["autoEnrichMetadata"], false);
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        assert!(state.identify.enabled());
    }

    async fn enrich_jobs(pool: &PgPool) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM jobs WHERE queue = 'enrich'")
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn turning_switch_on_kicks(pool: PgPool) {
        let (server, state, admin, _) = setup(pool.clone(), |s| {
            s.with_identify(IdentifySwitch::new(false, false))
        })
        .await;
        // Saving with the switch staying off, or turning it off, does not kick.
        for on in [false, false] {
            server
                .post("/api/system-settings")
                .authorization_bearer(&admin)
                .json(&json!({ "autoEnrichMetadata": on }))
                .await
                .assert_status_ok();
        }
        assert_eq!(enrich_jobs(&pool).await, 0);
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        assert!(state.identify.enabled());
        assert_eq!(enrich_jobs(&pool).await, 1, "turning it on kicks");
        // Already on: a second save does not kick again (the queued one would absorb it anyway).
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        assert_eq!(enrich_jobs(&pool).await, 1);
    }

    /// Review m5: a kick that fails (the job table unavailable) is logged; the save still
    /// answers 200 and the rest of it (concurrency, registration) still applies.
    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn failed_kick_still_saves(pool: PgPool) {
        use aether_net::{Bases, Net, NetConfig, Source};
        let switch = IdentifySwitch::new(false, false);
        let net = std::sync::Arc::new(Net::new(
            NetConfig::for_tests(Bases::all("http://127.0.0.1:9")),
            pool.clone(),
            switch.clone(),
        ));
        let (server, state, admin, _) = setup(pool.clone(), |s| {
            s.with_identify(switch).with_net(net.clone())
        })
        .await;
        sqlx::query("ALTER TABLE jobs RENAME TO jobs_gone")
            .execute(&pool)
            .await
            .unwrap();
        let res = server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({
                "autoEnrichMetadata": true,
                "enrichmentConcurrency": 2,
                "registrationOpen": false,
            }))
            .await;
        res.assert_status_ok();
        assert_eq!(res.json::<Value>()["registrationOpen"], false);
        assert!(state.identify.enabled());
        assert_eq!(net.concurrency(Source::Wikidata), Some(5));
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn locked_switch_on_does_not_kick(pool: PgPool) {
        let (server, _, admin, _) = setup(pool.clone(), |s| {
            s.with_identify(IdentifySwitch::new(true, false))
        })
        .await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        assert_eq!(
            enrich_jobs(&pool).await,
            0,
            "the effective switch stays off"
        );
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn locked_switch_keeps_stored_value_across_saves(pool: PgPool) {
        let (server, state, admin, _) = setup(pool.clone(), |s| {
            s.with_identify(IdentifySwitch::new(true, true))
        })
        .await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": true }))
            .await
            .assert_status_ok();
        let mut posted = get(&server, &admin).await;
        assert_eq!(posted["autoEnrichMetadata"], false);
        posted["enrichmentConcurrency"] = json!(4);
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&posted)
            .await
            .assert_status_ok();
        let kv = aether_db::settings_kv::load(&pool, &state.cipher)
            .await
            .unwrap();
        assert!(kv.auto_enrich_metadata, "stored true survives the save");
        assert_eq!(kv.enrichment_concurrency, 4);
        let body = get(&server, &admin).await;
        assert_eq!(body["autoEnrichMetadata"], false);
        assert_eq!(body["autoEnrichMetadataLocked"], true);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn unlocked_post_of_false_is_stored(pool: PgPool) {
        let (server, state, admin, _) = setup(pool.clone(), |s| s).await;
        server
            .post("/api/system-settings")
            .authorization_bearer(&admin)
            .json(&json!({ "autoEnrichMetadata": false }))
            .await
            .assert_status_ok();
        let kv = aether_db::settings_kv::load(&pool, &state.cipher)
            .await
            .unwrap();
        assert!(!kv.auto_enrich_metadata);
        assert!(!state.identify.enabled());
    }
}

// ---- POST /api/system-settings/test-fanart (M3a Task 20, spec §15.2, D-110) ----

mod test_fanart {
    use super::common;
    use aether_api::AppState;
    use aether_core::identify::IdentifySwitch;
    use aether_db::PgPool;
    use aether_net::testing::{Entry, Recording, Replay};
    use aether_net::{Bases, Net, NetConfig};
    use axum_test::{TestResponse, TestServer};
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use std::sync::Arc;

    const BEATLES: &str = "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d";
    const ROUTE: &str = "/api/system-settings/test-fanart";
    /// Contains characters that are percent-encoded on the wire.
    const STORED: &str = "stored/fanart+KEY-0001";
    const BODY_KEY: &str = "typed-fanart-KEY-0002";

    fn entry(key: &str, status: u16, body: Value) -> Entry {
        let encoded: String = key
            .bytes()
            .map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                    (b as char).to_string()
                }
                _ => format!("%{b:02X}"),
            })
            .collect();
        Entry {
            method: "GET".into(),
            url: format!("/music/{BEATLES}?api_key={encoded}"),
            status,
            headers: BTreeMap::new(),
            body,
            body_base64: None,
            request_body_sha256: None,
        }
    }

    fn beatles() -> Value {
        json!({"name": "The Beatles", "mbid_id": BEATLES, "artistthumb": [{"url": "https://assets.fanart.tv/t.jpg"}]})
    }

    /// A server whose `Net` answers from `entries`; the switch is shared by the state and `Net`.
    async fn setup(
        pool: PgPool,
        entries: Vec<Entry>,
        switch: IdentifySwitch,
    ) -> (TestServer, Replay, AppState, String, String) {
        let replay = Replay::start(Recording(entries)).await;
        let net = Arc::new(Net::new(
            NetConfig::for_tests(Bases::all(&replay.url())),
            pool.clone(),
            switch.clone(),
        ));
        let state = common::state(pool)
            .with_identify(switch)
            .with_net(net)
            .with_fanart_env_key(Some("env-fanart-KEY-0003".into()));
        let (_, admin) = common::user_with_token(&state, "ana").await;
        let (_, user) = common::user_with_token(&state, "ben").await;
        let server = TestServer::new(aether_api::router(state.clone())).unwrap();
        (server, replay, state, admin, user)
    }

    fn on() -> IdentifySwitch {
        IdentifySwitch::new(false, true)
    }

    async fn store_key(server: &TestServer, admin: &str) {
        // Stored but not enabled: the test still uses it.
        server
            .post("/api/system-settings")
            .authorization_bearer(admin)
            .json(&json!({ "fanartApiKey": STORED, "fanartEnabled": false }))
            .await
            .assert_status_ok();
    }

    async fn press(server: &TestServer, admin: &str, body: Value) -> TestResponse {
        server
            .post(ROUTE)
            .authorization_bearer(admin)
            .json(&body)
            .await
    }

    /// No response body, in any spelling, carries a key.
    fn no_key_in(res: &TestResponse) {
        let text = res.text();
        for k in [
            STORED,
            BODY_KEY,
            "stored%2Ffanart%2BKEY-0001",
            "env-fanart-KEY-0003",
        ] {
            assert!(!text.contains(k), "{text}");
        }
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_uses_stored_key(pool: PgPool) {
        let (server, replay, _, admin, _) =
            setup(pool, vec![entry(STORED, 200, beatles())], on()).await;
        store_key(&server, &admin).await;
        for body in [
            json!({}),
            json!({ "fanartApiKey": "" }),
            json!({ "fanartApiKey": "  " }),
        ] {
            let res = press(&server, &admin, body).await;
            res.assert_status_ok();
            res.assert_json(
                &json!({"success": true, "message": "Fanart.tv connection successful"}),
            );
        }
        assert_eq!(replay.asked().len(), 3);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_body_key_wins(pool: PgPool) {
        let (server, replay, _, admin, _) = setup(
            pool,
            vec![
                entry(BODY_KEY, 200, beatles()),
                entry(STORED, 401, json!({})),
            ],
            on(),
        )
        .await;
        store_key(&server, &admin).await;
        let res = press(
            &server,
            &admin,
            json!({ "fanartApiKey": format!(" {BODY_KEY} ") }),
        )
        .await;
        res.assert_status_ok();
        res.assert_json(&json!({"success": true, "message": "Fanart.tv connection successful"}));
        let asked = replay.asked();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].contains(BODY_KEY), "{asked:?}");
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_no_key_400(pool: PgPool) {
        // No body key and nothing stored: the env key is not used for the test.
        let (server, replay, _, admin, _) = setup(pool, vec![], on()).await;
        for body in [
            json!({}),
            json!({ "fanartApiKey": "" }),
            json!({ "fanartApiKey": null }),
        ] {
            let res = press(&server, &admin, body).await;
            res.assert_status_bad_request();
            res.assert_json(&json!({"error": "API key is required"}));
        }
        // No body at all is the same as an empty one.
        let res = server.post(ROUTE).authorization_bearer(&admin).await;
        res.assert_status_bad_request();
        res.assert_json(&json!({"error": "API key is required"}));
        assert!(replay.asked().is_empty());
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_bad_body_never_echoes(pool: PgPool) {
        let (server, replay, _, admin, _) = setup(pool, vec![], on()).await;
        for raw in [
            format!("\"{BODY_KEY}\""),
            format!("{{\"fanartApiKey\": \"{BODY_KEY}\""),
            format!("[\"{BODY_KEY}\"]"),
        ] {
            let res = server
                .post(ROUTE)
                .authorization_bearer(&admin)
                .content_type("application/json")
                .text(raw)
                .await;
            res.assert_status_bad_request();
            no_key_in(&res);
        }
        let res = press(&server, &admin, json!({ "fanartApiKey": 12345 })).await;
        res.assert_status_bad_request();
        assert!(replay.asked().is_empty());
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_identify_off_409_no_request(pool: PgPool) {
        for switch in [
            IdentifySwitch::new(true, true),
            IdentifySwitch::new(false, false),
        ] {
            let (server, replay, _, admin, _) =
                setup(pool.clone(), vec![entry(BODY_KEY, 200, beatles())], switch).await;
            let res = press(&server, &admin, json!({ "fanartApiKey": BODY_KEY })).await;
            res.assert_status(axum::http::StatusCode::CONFLICT);
            res.assert_json(&json!({"error": "Outbound lookups are turned off"}));
            assert!(replay.asked().is_empty());
            sqlx::query("DELETE FROM users")
                .execute(&pool)
                .await
                .unwrap();
        }
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_rejected_400(pool: PgPool) {
        let echo = json!({"status": "error", "error message": format!("Invalid API key {STORED}")});
        let (server, _replay, _, admin, _) = setup(
            pool,
            vec![entry(STORED, 401, echo), entry(BODY_KEY, 403, json!({}))],
            on(),
        )
        .await;
        store_key(&server, &admin).await;
        for body in [json!({}), json!({ "fanartApiKey": BODY_KEY })] {
            let res = press(&server, &admin, body).await;
            res.assert_status_bad_request();
            res.assert_json(&json!({"error": "Fanart.tv rejected the API key"}));
            no_key_in(&res);
        }
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_no_answer_502(pool: PgPool) {
        let echo = json!({"error": format!("upstream broke for key {BODY_KEY}")});
        let (server, _replay, _, admin, _) =
            setup(pool, vec![entry(BODY_KEY, 500, echo)], on()).await;
        let res = press(&server, &admin, json!({ "fanartApiKey": BODY_KEY })).await;
        res.assert_status(axum::http::StatusCode::BAD_GATEWAY);
        res.assert_json(&json!({"error": "Fanart.tv did not answer"}));
        no_key_in(&res);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_ok(pool: PgPool) {
        let (server, replay, _, admin, _) =
            setup(pool, vec![entry(BODY_KEY, 200, beatles())], on()).await;
        let res = press(&server, &admin, json!({ "fanartApiKey": BODY_KEY })).await;
        res.assert_status_ok();
        res.assert_json(&json!({"success": true, "message": "Fanart.tv connection successful"}));
        no_key_in(&res);
        assert_eq!(
            replay.asked(),
            [format!("GET /music/{BEATLES}?api_key={BODY_KEY}")]
        );
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_not_cached(pool: PgPool) {
        let (server, replay, state, admin, _) =
            setup(pool, vec![entry(BODY_KEY, 200, beatles())], on()).await;
        for _ in 0..2 {
            press(&server, &admin, json!({ "fanartApiKey": BODY_KEY }))
                .await
                .assert_status_ok();
        }
        assert_eq!(replay.asked().len(), 2, "two presses ask twice");
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM http_cache")
            .fetch_one(&state.pool)
            .await
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn test_fanart_non_admin_403(pool: PgPool) {
        let (server, replay, _, _, user) =
            setup(pool, vec![entry(BODY_KEY, 200, beatles())], on()).await;
        let res = press(&server, &user, json!({ "fanartApiKey": BODY_KEY })).await;
        res.assert_status_forbidden();
        res.assert_json(&json!({"error": "Admin access required"}));
        server
            .post(ROUTE)
            .json(&json!({ "fanartApiKey": BODY_KEY }))
            .await
            .assert_status_unauthorized();
        assert!(replay.asked().is_empty());
    }
}

// ---- interface language and theme per profile (D-287) ----

mod appearance {
    use super::*;
    use aether_api::AppState;
    use aether_test_support::profiles::{SeededAccount, SeededProfile, seed_two_accounts};

    fn token(state: &AppState, account: &SeededAccount, profile: &SeededProfile) -> String {
        let user = &account.user;
        state.jwt.issue_access(
            user.account(),
            profile.id,
            &user.username,
            &user.role,
            user.token_version,
        )
    }

    async fn post(
        server: &axum_test::TestServer,
        token: &str,
        body: Value,
    ) -> axum_test::TestResponse {
        server
            .post("/api/settings")
            .authorization_bearer(token)
            .json(&body)
            .await
    }

    async fn get(server: &axum_test::TestServer, token: &str) -> Value {
        server
            .get("/api/settings")
            .authorization_bearer(token)
            .await
            .json()
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn unset_by_default_and_valid_values_round_trip(pool: PgPool) {
        let state = common::state(pool);
        let (_, t) = common::user_with_token(&state, "ana").await;
        let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
        let first = get(&server, &t).await;
        assert_eq!(
            (first["uiLocale"].clone(), first["uiTheme"].clone()),
            (Value::Null, Value::Null)
        );
        for (locale, theme) in [
            ("pl", "daylight"),
            ("en", "graphite"),
            ("en", "midnight-slate"),
        ] {
            let saved: Value = server
                .post("/api/settings")
                .authorization_bearer(&t)
                .json(&json!({ "uiLocale": locale, "uiTheme": theme }))
                .await
                .json();
            assert_eq!(
                (saved["uiLocale"].as_str(), saved["uiTheme"].as_str()),
                (Some(locale), Some(theme))
            );
            let read = get(&server, &t).await;
            assert_eq!(
                (read["uiLocale"].as_str(), read["uiTheme"].as_str()),
                (Some(locale), Some(theme))
            );
        }
        // A partial save keeps the other choice and the other settings.
        let only_theme: Value = server
            .post("/api/settings")
            .authorization_bearer(&t)
            .json(&json!({ "uiTheme": "daylight", "playbackQuality": "low" }))
            .await
            .json();
        assert_eq!(only_theme["uiLocale"], "en");
        assert_eq!(only_theme["uiTheme"], "daylight");
        let other: Value = server
            .post("/api/settings")
            .authorization_bearer(&t)
            .json(&json!({ "wifiOnly": true }))
            .await
            .json();
        assert_eq!(
            (other["uiLocale"].as_str(), other["uiTheme"].as_str()),
            (Some("en"), Some("daylight"))
        );
        assert_eq!(other["playbackQuality"], "low");
        // `null` clears a choice back to the device/browser fallback.
        let cleared: Value = server
            .post("/api/settings")
            .authorization_bearer(&t)
            .json(&json!({ "uiLocale": null }))
            .await
            .json();
        assert_eq!(cleared["uiLocale"], Value::Null);
        assert_eq!(cleared["uiTheme"], "daylight");
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn invalid_and_unknown_values_are_400_and_write_nothing(pool: PgPool) {
        let state = common::state(pool.clone());
        let (_, t) = common::user_with_token(&state, "ana").await;
        let server = axum_test::TestServer::new(aether_api::router(state)).unwrap();
        for (body, path) in [
            (json!({ "uiLocale": "de" }), "uiLocale"),
            (json!({ "uiLocale": "PL" }), "uiLocale"),
            (json!({ "uiLocale": "pl-PL" }), "uiLocale"),
            (json!({ "uiLocale": "" }), "uiLocale"),
            (json!({ "uiLocale": 1 }), "uiLocale"),
            (json!({ "uiTheme": "url(evil)" }), "uiTheme"),
            (json!({ "uiTheme": "Daylight" }), "uiTheme"),
            (json!({ "uiTheme": "Abyss" }), "uiTheme"),
            (json!({ "uiTheme": "abyss-dark" }), "uiTheme"),
            (json!({ "uiTheme": "../../etc/passwd" }), "uiTheme"),
            (json!({ "uiTheme": ["daylight"] }), "uiTheme"),
            (
                json!({ "uiTheme": "daylight", "uiLocale": "xx" }),
                "uiLocale",
            ),
        ] {
            let res = post(&server, &t, body.clone()).await;
            res.assert_status_bad_request();
            let err: Value = res.json();
            let paths: Vec<&Value> = err["details"]
                .as_array()
                .unwrap()
                .iter()
                .map(|d| &d["path"][0])
                .collect();
            assert!(paths.contains(&&json!(path)), "{body}: {err}");
        }
        let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM user_settings")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            rows, 0,
            "a rejected body must not write (not even its valid fields)"
        );
        // The database refuses a value that bypassed the route.
        let bad = sqlx::query("INSERT INTO user_settings (profile_id, ui_theme) SELECT id, 'evil' FROM profiles LIMIT 1")
            .execute(&pool)
            .await;
        assert!(bad.is_err());
    }

    #[sqlx::test(migrator = "aether_db::MIGRATOR")]
    async fn each_profile_keeps_its_own_choice(pool: PgPool) {
        let state = common::state(pool.clone());
        let accounts = seed_two_accounts(&pool, &state.cipher).await;
        let server = axum_test::TestServer::new(aether_api::router(state.clone())).unwrap();
        let a = &accounts.a;
        let b = &accounts.b;
        let main = token(&state, a, &a.main);
        let kids = token(&state, a, &a.kids);
        let standard = token(&state, a, &a.standard);
        let other = token(&state, b, &b.main);
        // Main and kids profiles may both choose (same allowed values).
        for (t, locale, theme) in [(&kids, "pl", "daylight"), (&main, "en", "graphite")] {
            server
                .post("/api/settings")
                .authorization_bearer(t)
                .json(&json!({ "uiLocale": locale, "uiTheme": theme }))
                .await
                .assert_status_ok();
        }
        let k = get(&server, &kids).await;
        assert_eq!(k["profileId"], json!(a.kids.id.into_uuid()));
        assert_eq!(
            (k["uiLocale"].as_str(), k["uiTheme"].as_str()),
            (Some("pl"), Some("daylight"))
        );
        let m = get(&server, &main).await;
        assert_eq!(m["profileId"], json!(a.main.id.into_uuid()));
        assert_eq!(
            (m["uiLocale"].as_str(), m["uiTheme"].as_str()),
            (Some("en"), Some("graphite"))
        );
        // Untouched siblings and the other account see no choice.
        for t in [&standard, &other] {
            let s = get(&server, t).await;
            assert_eq!(
                (s["uiLocale"].clone(), s["uiTheme"].clone()),
                (Value::Null, Value::Null)
            );
        }
        // Clearing kids' language leaves main and kids' theme alone.
        server
            .post("/api/settings")
            .authorization_bearer(&kids)
            .json(&json!({ "uiLocale": null }))
            .await
            .assert_status_ok();
        let k = get(&server, &kids).await;
        assert_eq!(
            (k["uiLocale"].clone(), k["uiTheme"].as_str()),
            (Value::Null, Some("daylight"))
        );
        let m = get(&server, &main).await;
        assert_eq!(
            (m["uiLocale"].as_str(), m["uiTheme"].as_str()),
            (Some("en"), Some("graphite"))
        );
        let stored: Vec<(uuid::Uuid, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT profile_id, ui_locale, ui_theme FROM user_settings ORDER BY ui_theme",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        assert_eq!(
            stored,
            vec![
                (a.kids.id.into_uuid(), None, Some("daylight".into())),
                (
                    a.main.id.into_uuid(),
                    Some("en".into()),
                    Some("graphite".into())
                ),
            ]
        );
    }
}
