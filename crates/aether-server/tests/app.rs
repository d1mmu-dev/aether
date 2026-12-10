use aether_api::AppState;
use aether_core::config::Config;
use aether_db::PgPool;
use axum::http::{HeaderValue, StatusCode};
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

/// With no `web_proxy` (the embedded SSR off), the app has nothing to serve pages with: only
/// `/api` and `/rest` answer, everything else falls to axum's bare 404 (D-169: the legacy
/// static-export path and its path-to-query redirects were removed in M10).
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn without_the_embedded_ssr_only_the_api_answers(pool: PgPool) {
    let server = server(pool, &config(&[]));
    server.get("/api/health").await.assert_status_ok();
    server.get("/").await.assert_status(StatusCode::NOT_FOUND);
    server
        .get("/album/abc")
        .await
        .assert_status(StatusCode::NOT_FOUND);
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_old_library_link_redirects_to_the_collection(pool: PgPool) {
    let res = server(pool, &config(&[])).get("/library").await;
    res.assert_status(StatusCode::PERMANENT_REDIRECT);
    assert_eq!(res.header("location"), "/collection");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn api_still_wins_over_an_unmatched_path(pool: PgPool) {
    let server = server(pool, &config(&[]));
    server.get("/api/health").await.assert_status_ok();
    let res = server.get("/api/nope").await;
    res.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.json::<serde_json::Value>()["error"], "Not found");
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn security_headers_on_every_response(pool: PgPool) {
    let server = server(pool, &config(&[]));
    for path in ["/", "/api/health"] {
        let res = server.get(path).await;
        assert_eq!(res.header("x-frame-options"), "DENY", "{path}");
        assert_eq!(res.header("x-content-type-options"), "nosniff");
        assert_eq!(
            res.header("referrer-policy"),
            "strict-origin-when-cross-origin"
        );
        assert!(
            res.header("content-security-policy")
                .to_str()
                .unwrap()
                .contains("frame-ancestors 'none'")
        );
        // Audit F-3: injected inline script never runs.
        let csp = res.header("content-security-policy");
        let csp = csp.to_str().unwrap();
        let script = csp
            .split(';')
            .find(|d| d.trim().starts_with("script-src"))
            .unwrap();
        assert!(!script.contains("unsafe-inline"), "{script}");
        // Security review TM-005: no string is ever run as code; WebAssembly still compiles.
        assert_eq!(script.trim(), "script-src 'self' 'wasm-unsafe-eval'");
        assert!(!csp.contains("ws:"), "{csp}");
        // aether-web's embedded Montserrat is a data: URI; `font-src 'self'` alone silently drops it.
        assert!(
            res.header("content-security-policy")
                .to_str()
                .unwrap()
                .contains("font-src 'self' data:")
        );
        assert_eq!(
            res.header("permissions-policy"),
            "camera=(), microphone=(), geolocation=()"
        );
    }
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn cors_allows_listed_origins_only(pool: PgPool) {
    let server = server(pool, &config(&["https://ok.example"]));
    let res = server
        .get("/api/health")
        .add_header("origin", "https://ok.example")
        .await;
    assert_eq!(
        res.header("access-control-allow-origin"),
        "https://ok.example"
    );
    let res = server
        .get("/api/health")
        .add_header("origin", "https://evil.example")
        .await;
    assert!(res.maybe_header("access-control-allow-origin").is_none());
}

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn cors_allows_any_origin_when_unset(pool: PgPool) {
    let server = server(pool, &config(&[]));
    let res = server
        .get("/api/health")
        .add_header("origin", "https://any.example")
        .await;
    assert_eq!(
        res.header("access-control-allow-origin"),
        HeaderValue::from_static("*")
    );
}

/// Audit A-5: behind a trusted proxy the sign-in limiter blocks the forwarded client, not the
/// proxy every client shares. (In-process requests have the peer `0.0.0.0`: trust it here.)
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn behind_a_trusted_proxy_the_limiter_blocks_the_forwarded_client(pool: PgPool) {
    let mut cfg = config(&[]);
    cfg.trusted_proxies = vec!["0.0.0.0/32".parse().unwrap()];
    let server = server(pool, &cfg);
    let attempt = |client: &'static str| {
        server
            .post("/api/auth/login")
            .add_header("x-forwarded-for", client)
            .json(&serde_json::json!({"username": "ana", "password": "wrong-password"}))
    };
    for _ in 0..aether_api::login_limit::FREE_FAILURES {
        attempt("198.51.100.1")
            .await
            .assert_status(StatusCode::UNAUTHORIZED);
    }
    attempt("198.51.100.1")
        .await
        .assert_status(StatusCode::TOO_MANY_REQUESTS);
    attempt("198.51.100.2")
        .await
        .assert_status(StatusCode::UNAUTHORIZED);
}

/// Security review D: `X-Forwarded-Proto` counts only from a trusted proxy, and behind one over
/// HTTPS every answer carries HSTS.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn hsts_only_behind_a_trusted_https_proxy(pool: PgPool) {
    async fn hsts(server: &axum_test::TestServer) -> Option<HeaderValue> {
        server
            .get("/api/health")
            .add_header("x-forwarded-proto", "https")
            .await
            .maybe_header("strict-transport-security")
    }
    let untrusted = server(pool.clone(), &config(&[]));
    assert_eq!(hsts(&untrusted).await, None);
    let mut cfg = config(&[]);
    cfg.trusted_proxies = vec!["0.0.0.0/32".parse().unwrap()];
    let trusted = server(pool, &cfg);
    assert_eq!(
        hsts(&trusted).await,
        Some(HeaderValue::from_static("max-age=31536000"))
    );
}
