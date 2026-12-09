use aether_api::AppState;
use aether_core::config::Config;
use aether_db::PgPool;
use axum_test::TestServer;

fn config(origins: &[&str]) -> Config {
    Config {
        database_url: "unused".into(),
        data_dir: "/tmp".into(),
        music_path: "/tmp".into(),
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        web_build_dir: None,
        web_ssr_port: aether_core::config::DEFAULT_WEB_SSR_PORT,
        allowed_origins: origins.iter().map(|s| s.to_string()).collect(),
        trusted_proxies: vec![],
        log_level: "info".into(),
        session_secret: None,
        settings_encryption_key: None,
        watch_mode: aether_core::config::WatchMode::Auto,
        watch_poll_secs: 60,
        organize_target: None,
        transcode_cache_mb: 2048,
        artwork_cache_mb: 512,
        public_url: None,
        library_sync_cron: None,
        identify_env_off: false,
        contact: aether_core::config::DEFAULT_CONTACT.into(),
        musicbrainz_base_url: aether_core::config::DEFAULT_MUSICBRAINZ_BASE_URL.into(),
        itunes_base_url: aether_core::config::DEFAULT_ITUNES_BASE_URL.into(),
        fingerprint_workers: 1,
        clap_model_dir: None,
        disable_clap: false,
        musicnn_model_dir: None,
        disable_musicnn: false,
        analysis_workers: None,
        snapshot_dir: None,
        snapshot_max_bytes: None,
        snapshot_max_concurrent: None,
        vibe_asset_dir: None,
        vibe_exact_max: aether_core::config::DEFAULT_VIBE_EXACT_MAX,
        slskd_completed_dir: None,
        slskd_managed: None,
        acoustid_disabled: false,
        acoustid_client_key: None,
        fanart_api_key: None,
        clap_runtime: Default::default(),
    }
}

fn server(pool: PgPool, config: &Config) -> TestServer {
    TestServer::new(aether_server::app(AppState::new(pool, "s"), config)).unwrap()
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn rest_cors_ignores_allowed_origins(pool: PgPool) {
    let server = server(pool, &config(&["https://a.example"]));

    let res = server
        .get("/rest/getOpenSubsonicExtensions.view")
        .add_header("origin", "https://b.example")
        .await;
    res.assert_status_ok();
    assert_eq!(res.header("access-control-allow-origin"), "*");

    let res = server
        .method(axum::http::Method::OPTIONS, "/rest/ping.view")
        .add_header("origin", "https://b.example")
        .add_header("access-control-request-method", "GET")
        .add_header("access-control-request-headers", "x-whatever")
        .await;
    assert_eq!(res.header("access-control-allow-origin"), "*");
    assert!(
        res.maybe_header("access-control-allow-credentials")
            .is_none()
    );

    let res = server
        .get("/api/health")
        .add_header("origin", "https://b.example")
        .await;
    res.assert_status_ok();
    assert!(res.maybe_header("access-control-allow-origin").is_none());
}

/// `/rest` never falls to a page route: the subsonic router answers an unknown `.view` itself
/// (D-169: there is no legacy static export to fall through to any more).
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn rest_paths_never_fall_to_a_page_route(pool: PgPool) {
    let server = server(pool, &config(&[]));

    let res = server.get("/rest/nothing.view").await;
    let body = res.text();
    // Auth runs before the not-implemented answer, so an anonymous probe gets 10.
    assert!(body.contains("subsonic-response"), "{body}");
    assert!(body.contains("Required parameter is missing: u"), "{body}");
}

/// D-089: a client stuck in a loop is stopped per address; other counts are untouched.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn runaway_clients_get_429(pool: PgPool) {
    let server = server(pool, &config(&[]));
    for _ in 0..1500 {
        server.get("/rest/ping.view").await;
    }
    let refused = server.get("/rest/ping.view").await;
    refused.assert_status(axum::http::StatusCode::TOO_MANY_REQUESTS);
    let wait: u64 = refused
        .header("retry-after")
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait), "{wait}");
    // Covers, the web API and health checks count apart.
    let cover = server.get("/rest/getCoverArt.view").await;
    assert_ne!(
        cover.status_code(),
        axum::http::StatusCode::TOO_MANY_REQUESTS
    );
    let me = server.get("/api/auth/me").await;
    me.assert_status(axum::http::StatusCode::UNAUTHORIZED);
    server.get("/api/health").await.assert_status_ok();
}
