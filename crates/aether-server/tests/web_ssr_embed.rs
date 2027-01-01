//! M9 Task 3: the embedded vertigo SSR server and the allow-list proxy in front of it.
//!
//! * the proxy forwards exactly the `aether-web` routes (and the build's wasm and JavaScript) and nothing else;
//! * a page fetched through it is markup rendered by the wasm in wasmtime, not an empty shell;
//! * a dead SSR task ends the process with a non-zero status (crash and restart).
//!
//! The real-SSR test needs `vertigo build` output (`crates/aether-web/build`, or
//! `AETHER_WEB_BUILD_DIR`). Without it the test says so and returns; set `AETHER_WEB_REQUIRE_BUILD=1`
//! (CI, after `tools/verify-aether-web-build.sh`) to make a missing build a failure instead.

use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use aether_api::AppState;
use aether_core::config::Config;
use aether_db::PgPool;
use aether_server::web_proxy::{self, WebProxy};
use aether_server::web_ssr::{self, WebSsr};
use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::routing::get;
use tokio_util::sync::CancellationToken;

fn free_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// Serves `router` on a loopback port, for the life of the test.
async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    format!("http://{addr}")
}

fn config() -> Config {
    Config {
        database_url: "unused".into(),
        data_dir: "/tmp".into(),
        music_path: "/tmp".into(),
        bind_addr: "127.0.0.1:0".parse().unwrap(),
        web_build_dir: None,
        web_ssr_port: aether_core::config::DEFAULT_WEB_SSR_PORT,
        allowed_origins: vec![],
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

/// A stand-in for the SSR server that answers `ssr:<path>` and counts what reaches it.
async fn stub_ssr() -> (u16, Arc<AtomicUsize>) {
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let router = Router::new().fallback(move |req: Request| {
        let counter = counter.clone();
        async move {
            counter.fetch_add(1, Ordering::SeqCst);
            format!("ssr:{}", req.uri().path())
        }
    });
    let base = serve(router).await;
    (base.rsplit(':').next().unwrap().parse().unwrap(), hits)
}

const ASSETS: [&str; 3] = [
    "/build/aether_web.AAAA.wasm",
    "/build/wasm_run.BBBB.js",
    "/build/runtime.CCCC.js",
];

#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn only_the_aether_web_routes_are_proxied(pool: PgPool) {
    let (ssr_port, hits) = stub_ssr().await;
    let proxy = Arc::new(WebProxy::new(ssr_port, ASSETS.map(String::from).to_vec()));
    let app = aether_server::app_with_web(AppState::new(pool, "s"), &config(), Some(proxy));
    let base = serve(app).await;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let get = |path: &'static str| {
        let http = http.clone();
        let url = format!("{base}{path}");
        async move {
            let res = http.get(url).send().await.unwrap();
            (res.status(), res.text().await.unwrap())
        }
    };

    // Proxied: the pages, below-page paths with a query, and exactly the build assets.
    for path in [
        "/",
        "/login",
        "/setup",
        "/onboarding",
        "/sync",
        "/collection",
        "/collection/albums?artist=1",
        "/collection/tracks",
        "/search",
        "/playlists",
        "/playlists/0b1c2d3e",
        "/settings",
        "/profiles",
        "/podcasts",
        "/podcasts/show?id=0b1c2d3e",
        "/podcasts/category?id=1303",
        "/vibe",
        "/vibe?track=0b1c2d3e",
        "/radio",
        "/stats",
        "/soulseek",
        "/identification",
        "/identification?album=0b1c2d3e",
        "/organizer",
        "/duplicates",
        "/library-health",
        "/mix?id=deep-cuts-2026-11-22",
        "/album?id=0b1c2d3e",
        "/artist?id=0b1c2d3e",
        "/changelog",
        ASSETS[0],
        ASSETS[1],
        ASSETS[2],
    ] {
        let before = hits.load(Ordering::SeqCst);
        let (status, body) = get(path).await;
        let bare = path.split('?').next().unwrap();
        assert_eq!(
            (status, body.as_str()),
            (StatusCode::OK, &*format!("ssr:{bare}")),
            "{path}"
        );
        assert_eq!(hits.load(Ordering::SeqCst), before + 1, "{path}");
    }

    // Not proxied: everything else gets aether-server's own routing, byte for byte what it is
    // without the proxy. None of these may reach the SSR server.
    let reached = hits.load(Ordering::SeqCst);
    let (status, body) = get("/api/health").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!body.starts_with("ssr:"), "{body}");
    let (status, body) = get("/api/nope").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(body.contains("Not found"), "{body}");
    let (status, body) = get("/rest/ping.view").await;
    assert!(!body.starts_with("ssr:"), "{status} {body}");
    // No aether-web page exists yet for audiobooks (deferred, owner decision); it is simply
    // unmatched (D-169: no legacy export falls back to anything else here any more).
    for path in [
        "/audiobooks/",
        "/no/such/page",
        "/loginx",
        "/searching",
        "/vibes",
        "/radios",
        "/statistics",
        "/soulseeks",
        "/identifications",
        "/organizers",
        "/duplicate",
        "/library-healths",
        "/mixes",
        "/albums",
        "/artists",
        "/changelogs",
        "/collections",
        "/playlist",
        "/x/login",
        "/build/",
        "/build/other.wasm",
        "/build/aether_web.AAAA.wasm.map",
        "/_next/static/app.js",
    ] {
        let (status, _body) = get(path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        reached,
        "an unrelated path reached the SSR server"
    );

    // A browser on an unknown address gets aether-web's own "not found"; the APIs keep theirs.
    let open = |path: &'static str| {
        http.get(format!("{base}{path}"))
            .header("accept", "text/html,application/xhtml+xml")
            .send()
    };
    let res = open("/no/such/page").await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(res.text().await.unwrap(), "ssr:/no/such/page");
    assert_eq!(hits.load(Ordering::SeqCst), reached + 1);
    for path in ["/api/nope", "/rest/nope"] {
        let text = open(path).await.unwrap().text().await.unwrap();
        assert!(!text.starts_with("ssr:"), "{path} {text}");
    }
    let reached = hits.load(Ordering::SeqCst);

    // Only reads are forwarded: a POST to a page route is aether-server's to answer.
    let res = http.post(format!("{base}/login")).send().await.unwrap();
    assert_ne!(res.text().await.unwrap(), "ssr:/login");
    assert_eq!(hits.load(Ordering::SeqCst), reached);
}

/// Without `web_build_dir` set at all the app has no page fallback of its own, only axum's
/// built-in 404 (D-169: the legacy static-export path was removed in M10).
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn the_proxy_works_with_no_other_fallback(pool: PgPool) {
    let (ssr_port, hits) = stub_ssr().await;
    let proxy = Arc::new(WebProxy::new(ssr_port, vec![]));
    let app = aether_server::app_with_web(AppState::new(pool, "s"), &config(), Some(proxy));
    let base = serve(app).await;
    for path in ["/", "/login", "/collection/albums", "/playlists/x"] {
        let res = reqwest::get(format!("{base}{path}")).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{path}");
        assert_eq!(res.text().await.unwrap(), format!("ssr:{path}"));
    }
    let reached = hits.load(Ordering::SeqCst);
    for path in ["/audiobooks", "/nope", "/loginx", "/build/x"] {
        let res = reqwest::get(format!("{base}{path}")).await.unwrap();
        assert_eq!(res.status(), StatusCode::NOT_FOUND, "{path}");
    }
    assert_eq!(
        reqwest::get(format!("{base}/api/health"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(hits.load(Ordering::SeqCst), reached);
}

#[tokio::test]
async fn a_bad_gateway_when_the_ssr_server_is_gone() {
    // Bound but never listening: connections are refused, and the port stays ours, so the
    // server below cannot be handed the same port (which made the proxy call itself: 431).
    let held = tokio::net::TcpSocket::new_v4().unwrap();
    held.bind((Ipv4Addr::LOCALHOST, 0).into()).unwrap();
    let port = held.local_addr().unwrap().port();
    let app = web_proxy::layer(
        Router::new().route("/ok", get(|| async { "ok" })),
        Arc::new(WebProxy::new(port, vec![])),
    );
    let base = serve(app).await;
    let res = reqwest::get(format!("{base}/login")).await.unwrap();
    assert_eq!(res.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        reqwest::get(format!("{base}/ok"))
            .await
            .unwrap()
            .text()
            .await
            .unwrap(),
        "ok"
    );
}

// ---- real SSR -----------------------------------------------------------------------------

fn build_dir() -> Option<PathBuf> {
    let dir = std::env::var_os("AETHER_WEB_BUILD_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../aether-web/build"));
    if dir.join("index.json").is_file() {
        return Some(dir.canonicalize().unwrap());
    }
    assert!(
        std::env::var_os("AETHER_WEB_REQUIRE_BUILD").is_none(),
        "no `vertigo build` output at {}; run tools/verify-aether-web-build.sh",
        dir.display()
    );
    eprintln!("SKIPPED: no `vertigo build` output at {}", dir.display());
    None
}

/// What the browser gets for `/login` is HTML the embedded wasmtime rendered from `aether-web`'s
/// own view code, through the proxy and the whole app. One test only: vertigo keeps its server
/// state in a process-wide table.
#[sqlx::test(migrator = "aether_db::MIGRATOR")]
async fn login_is_server_rendered_markup(pool: PgPool) {
    let Some(dir) = build_dir() else { return };
    let stop = CancellationToken::new();
    let cache = tempfile::tempdir().unwrap();
    let compiled = cache.path().join("ssr.cwasm");
    let status = Command::new(env!("CARGO_BIN_EXE_aether"))
        .args([web_ssr::PRECOMPILE_SUBCOMMAND.as_ref(), dir.as_os_str()])
        .arg(&compiled)
        .status()
        .unwrap();
    assert!(status.success() && compiled.is_file(), "{status}");
    let ssr = WebSsr::start(
        &dir,
        free_port(),
        "http://127.0.0.1:1".into(),
        Some(compiled),
        stop.clone(),
    )
    .await
    .expect("the embedded SSR server starts");
    let app =
        aether_server::app_with_web(AppState::new(pool, "s"), &config(), Some(ssr.proxy.clone()));
    let base = serve(app).await;

    let res = reqwest::get(format!("{base}/login")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let content_type = res.headers()["content-type"].to_str().unwrap().to_owned();
    assert!(content_type.starts_with("text/html"), "{content_type}");
    // Every script of the build is served: `wasm_run.js` imports its chunks by these paths, and
    // without them the page never starts.
    let prefix = dir.to_str().unwrap();
    let mut scripts = 0;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name.ends_with(".js") {
            let script = reqwest::get(format!("{base}{prefix}/{name}"))
                .await
                .unwrap();
            assert_eq!(script.status(), StatusCode::OK, "{name}");
            let kind = script.headers()["content-type"].to_str().unwrap();
            assert!(kind.contains("javascript"), "{name}: {kind}");
            scripts += 1;
        }
    }
    assert!(scripts > 1, "wasm_run.js and its chunks, found {scripts}");
    // The app-wide headers still apply to proxied pages.
    assert_eq!(res.headers()["x-content-type-options"], "nosniff");
    let html = res.text().await.unwrap();
    // Markup that exists only because `aether-web`'s login view ran on the server:
    assert!(html.contains("Welcome back"), "{html}");
    assert!(html.contains("<form"), "{html}");
    assert!(
        html.contains(r#"placeholder="Enter your username""#),
        "{html}"
    );
    assert!(html.contains(">Sign In</button>"), "{html}");
    // ... plus the precompiled stylesheet and the bootstrap vertigo adds around it. Not a bare shell:
    assert!(
        html.contains("<style>") && html.contains("data-vertigo-run-wasm"),
        "{html}"
    );
    assert!(!html.contains("<body></body>"), "{html}");

    // A different route renders different markup (so it is not one canned page) ...
    let setup = reqwest::get(format!("{base}/setup"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!setup.contains("Welcome back"), "{setup}");
    assert!(setup.contains(">Loading…</p>"), "{setup}");
    let profiles = reqwest::get(format!("{base}/profiles")).await.unwrap();
    assert_eq!(profiles.status(), StatusCode::OK);
    let profiles = profiles.text().await.unwrap();
    assert!(profiles.contains("Who&#x27;s listening?"), "{profiles}");
    assert!(profiles.contains("data-vertigo-run-wasm"), "{profiles}");
    // Public SSR shell only: no account-local names or API data at render time.
    assert!(profiles.contains(">Loading…</p>"), "{profiles}");
    // ... and `/` and `/playlists/<id>` render too (rendered markup, not a static shell).
    let home = reqwest::get(format!("{base}/"))
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(home.contains("data-vertigo-run-wasm"), "{home}");
    // `/` is the Home page (M10): the greeting and every section's header and blanks; the rows load in the browser.
    assert!(
        home.contains(r#"data-testid="home-page""#)
            && home.contains(r#"data-testid="home-hero""#)
            && home.contains(r#"data-testid="home-library-radio""#)
            && home.contains(r#"data-testid="home-continue-listening""#)
            && home.contains(r#"data-testid="home-recently-added""#)
            && home.contains(r#"data-testid="home-made-for-you""#)
            && home.contains(r#"data-testid="home-recommended""#)
            && home.contains(r#"data-testid="home-popular-podcasts""#)
            && home.contains("Made For You"),
        "{home}"
    );
    let playlist = reqwest::get(format!(
        "{base}/playlists/00000000-0000-0000-0000-000000000000"
    ))
    .await
    .unwrap();
    assert_eq!(playlist.status(), StatusCode::OK);
    // The vibe page (M10): its public shell (features and map load in the browser) and its nav items.
    let vibe = reqwest::get(format!(
        "{base}/vibe?track=00000000-0000-0000-0000-000000000000"
    ))
    .await
    .unwrap();
    assert_eq!(vibe.status(), StatusCode::OK);
    let vibe = vibe.text().await.unwrap();
    assert!(
        vibe.contains(r#"data-testid="vibe-page""#) && vibe.contains("Charting your library"),
        "{vibe}"
    );
    assert!(vibe.contains(r#"href="/vibe""#), "{vibe}");
    // The radio page (M5b Phase F): its public shell (the stations load in the browser) and its nav item.
    let radio = reqwest::get(format!("{base}/radio")).await.unwrap();
    assert_eq!(radio.status(), StatusCode::OK);
    let radio = radio.text().await.unwrap();
    assert!(
        radio.contains(r#"data-testid="radio-page""#)
            && radio.contains("Endless shuffles from your own music"),
        "{radio}"
    );
    assert!(radio.contains(r#"href="/radio""#), "{radio}");
    // The Soulseek page (M7 Task 5b): its public shell; who may use it is decided in the browser.
    let soulseek = reqwest::get(format!("{base}/soulseek")).await.unwrap();
    assert_eq!(soulseek.status(), StatusCode::OK);
    let soulseek = soulseek.text().await.unwrap();
    assert!(
        soulseek.contains(r#"data-testid="soulseek-page""#)
            && soulseek.contains("Soulseek downloads"),
        "{soulseek}"
    );
    // M10 statistics: public loading shell, with no profile listening data rendered on the server.
    let stats = reqwest::get(format!("{base}/stats")).await.unwrap();
    assert_eq!(stats.status(), StatusCode::OK);
    let stats = stats.text().await.unwrap();
    assert!(stats.contains(r#"data-testid="stats-page""#), "{stats}");
    // The page has no heading of its own since its chapters (M10 S11): the period switch is its shell.
    assert!(stats.contains(r#"data-stats-period="all""#), "{stats}");
    assert!(stats.contains(r#"data-stats="loading""#), "{stats}");
    assert!(!stats.contains(r#"data-stats="ready""#), "{stats}");

    // M10 identification (D-415 actions): a public shell; who may read stored proposals or act on them is
    // decided in the browser (and by the server's admin-only routes), so nothing about the library is
    // rendered here.
    let review = reqwest::get(format!("{base}/identification"))
        .await
        .unwrap();
    assert_eq!(review.status(), StatusCode::OK);
    let review = review.text().await.unwrap();
    assert!(
        review.contains(r#"data-testid="identification-page""#),
        "{review}"
    );
    assert!(
        !review.contains(r#"data-identification="actions""#),
        "{review}"
    );
    assert!(review.contains("Metadata identification"), "{review}");
    assert!(
        !review.contains(r#"data-testid="identification-row""#),
        "{review}"
    );

    // A mix's page (M5b Phase F): its public shell (the mix loads in the browser)).
    let mix = reqwest::get(format!("{base}/mix?id=deep-cuts-2026-11-22"))
        .await
        .unwrap();
    assert_eq!(mix.status(), StatusCode::OK);
    let mix = mix.text().await.unwrap();
    assert!(mix.contains(r#"data-testid="mix-loading""#), "{mix}");

    // M10 album and artist pages: public loading shells; the library data loads in the browser.
    for (path, testid) in [
        (
            "/album?id=00000000-0000-0000-0000-000000000000",
            "album-page",
        ),
        (
            "/artist?id=00000000-0000-0000-0000-000000000000",
            "artist-page",
        ),
    ] {
        let page = reqwest::get(format!("{base}{path}")).await.unwrap();
        assert_eq!(page.status(), StatusCode::OK, "{path}");
        let page = page.text().await.unwrap();
        assert!(
            page.contains(&format!(r#"data-testid="{testid}""#)),
            "{path}: {page}"
        );
        assert!(
            page.contains(r#"data-testid="detail-loading""#),
            "{path}: {page}"
        );
        assert!(!page.contains(r#"data-state="ready""#), "{path}: {page}");
    }

    // M10 changelog: a public loading shell; the releases load in the browser.
    let changelog = reqwest::get(format!("{base}/changelog")).await.unwrap();
    assert_eq!(changelog.status(), StatusCode::OK);
    let changelog = changelog.text().await.unwrap();
    assert!(
        changelog.contains(r#"data-testid="changelog-page""#),
        "{changelog}"
    );
    assert!(changelog.contains(r#"data-state="loading""#), "{changelog}");
    assert!(
        !changelog.contains(r#"data-testid="changelog-entry""#),
        "{changelog}"
    );

    // The two files the page names are served through the proxy; others in the directory are not.
    let attr = |name: &str| -> String {
        let at = html.find(name).unwrap() + name.len();
        html[at..].split('"').next().unwrap().to_owned()
    };
    let wasm = attr(r#"data-vertigo-run-wasm=""#);
    let js = attr(r#"src=""#);
    let res = reqwest::get(format!("{base}{wasm}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK, "{wasm}");
    assert_eq!(&res.bytes().await.unwrap()[..4], b"\0asm");
    let res = reqwest::get(format!("{base}{js}")).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK, "{js}");
    let index = format!("{}/index.json", wasm.rsplit_once('/').unwrap().0);
    let res = reqwest::get(format!("{base}{index}")).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::NOT_FOUND,
        "{index} must not be served"
    );

    // Not-aether-web paths keep the app's routing while the SSR server is up: no aether-web page
    // exists for audiobooks yet (deferred, owner decision), so it is unmatched (D-169).
    assert_eq!(
        reqwest::get(format!("{base}/audiobooks/"))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        reqwest::get(format!("{base}/api/health"))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    stop.cancel();
}

// ---- liveness: crash and restart ----------------------------------------------------------

/// A server that never ends on its own, like axum's.
fn endless_server() -> impl std::future::Future<Output = std::io::Result<()>> + Unpin {
    Box::pin(std::future::pending())
}

fn fake_ssr<F, E>(task: F, stop: &CancellationToken) -> WebSsr
where
    F: std::future::Future<Output = Result<(), E>> + Send + 'static,
    E: std::fmt::Debug + Send + 'static,
{
    WebSsr::from_task(Arc::new(WebProxy::new(1, vec![])), task, stop.clone())
}

const GRACE: Duration = Duration::from_millis(300);

#[tokio::test]
async fn a_panicking_ssr_task_ends_serving_with_an_error() {
    let stop = CancellationToken::new();
    let mut ssr = fake_ssr(
        async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            if true {
                panic!("wasm trapped");
            }
            Ok::<(), String>(())
        },
        &stop,
    );
    let mut server = endless_server();
    let started = Instant::now();
    let err = web_ssr::serve(&mut server, Some(&mut ssr), &stop, GRACE)
        .await
        .expect_err("a dead SSR task must be an error");
    assert!(err.to_string().contains("panicked"), "{err}");
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(
        stop.is_cancelled(),
        "the rest of the process is told to stop"
    );
}

#[tokio::test]
async fn a_failing_ssr_task_ends_serving_with_an_error() {
    // What vertigo returns when the port cannot be bound: `Err(ErrorCode::ServeCantOpenPort)`.
    let stop = CancellationToken::new();
    let mut ssr = fake_ssr(async { Err::<(), _>("ServeCantOpenPort") }, &stop);
    let err = web_ssr::serve(&mut endless_server(), Some(&mut ssr), &stop, GRACE)
        .await
        .expect_err("a failed SSR task must be an error");
    assert!(err.to_string().contains("ServeCantOpenPort"), "{err}");
}

#[tokio::test]
async fn an_ssr_task_that_just_returns_is_an_error_too() {
    let stop = CancellationToken::new();
    let mut ssr = fake_ssr(async { Ok::<(), String>(()) }, &stop);
    let err = web_ssr::serve(&mut endless_server(), Some(&mut ssr), &stop, GRACE)
        .await
        .expect_err("returning without a shutdown request is a failure");
    assert!(
        err.to_string().contains("no shutdown was requested"),
        "{err}"
    );
}

#[tokio::test]
async fn a_requested_shutdown_is_not_a_failure() {
    // vertigo's server also stops on SIGTERM by itself: it returns Ok, and the shutdown that
    // explains it is requested at about the same moment.
    let stop = CancellationToken::new();
    let task_stop = stop.clone();
    let mut ssr = fake_ssr(
        async move {
            task_stop.cancelled().await;
            Ok::<(), String>(())
        },
        &stop,
    );
    let trigger = stop.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        trigger.cancel();
    });
    let mut server = endless_server();
    web_ssr::serve(&mut server, Some(&mut ssr), &stop, GRACE)
        .await
        .expect("a clean shutdown is Ok");
}

#[tokio::test]
async fn without_ssr_the_server_alone_decides() {
    let stop = CancellationToken::new();
    let mut server = Box::pin(async { Ok::<(), std::io::Error>(()) });
    web_ssr::serve(&mut server, None, &stop, GRACE)
        .await
        .unwrap();
    let mut failing = Box::pin(async { Err(std::io::Error::other("bind")) });
    web_ssr::serve(&mut failing, None, &stop, GRACE)
        .await
        .unwrap_err();
}

#[tokio::test]
async fn start_fails_on_a_busy_port_and_on_a_bad_build() {
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = busy.local_addr().unwrap().port();
    let empty = tempfile::tempdir().unwrap();
    let stop = CancellationToken::new();
    let err = WebSsr::start(
        empty.path(),
        port,
        "http://127.0.0.1:1".into(),
        None,
        stop.clone(),
    )
    .await
    .err()
    .expect("no index.json");
    assert!(
        err.to_string().contains("not a `vertigo build` output"),
        "{err}"
    );

    // A real build dir but an occupied port: refused at once, not after vertigo's 20 s wait.
    let Some(dir) = build_dir() else { return };
    let started = Instant::now();
    let err = WebSsr::start(&dir, port, "http://127.0.0.1:1".into(), None, stop)
        .await
        .err()
        .expect("port in use");
    assert!(format!("{err:#}").contains("is not free"), "{err:#}");
    assert!(started.elapsed() < Duration::from_secs(5));
}

/// The real binary: a bad SSR setup is a failed start with a non-zero status, before it touches
/// the database (so none is needed here).
#[test]
fn the_process_exits_non_zero_when_the_ssr_server_cannot_start() {
    let data = tempfile::tempdir().unwrap();
    let busy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = busy.local_addr().unwrap().port().to_string();
    let empty = tempfile::tempdir().unwrap();
    let mut cases = vec![(empty.path().to_path_buf(), free_port().to_string())];
    if let Some(dir) = build_dir() {
        cases.push((dir, port));
    }
    for (build, ssr_port) in cases {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_aether"));
        cmd.env_clear();
        // The cleared environment is the server's configuration. The dynamic loader path is
        // not: the pinned libsoxr lives in a private prefix reached only through
        // LD_LIBRARY_PATH (CI, Dockerfile), and without it the binary cannot even start.
        if let Some(path) = std::env::var_os("LD_LIBRARY_PATH") {
            cmd.env("LD_LIBRARY_PATH", path);
        }
        let out = cmd
            .env("DATABASE_URL", "postgres://nobody@127.0.0.1:1/none")
            .env("AETHER_DATA_DIR", data.path())
            .env("AETHER_WEB_BUILD_DIR", &build)
            .env("AETHER_WEB_SSR_PORT", &ssr_port)
            .env("PORT", free_port().to_string())
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "{build:?} {ssr_port}: {:?} {stderr}",
            out.status
        );
        assert!(
            stderr.contains("embedded aether-web SSR server"),
            "{stderr}"
        );
    }
}
