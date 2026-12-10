//! The installable-app files at the site root (upstream kima-hub `app/manifest.webmanifest`, `public/sw.js`,
//! `public/offline.html`, `app/favicon.ico` and the icons): embedded in the binary, served without a session.
//! The icons are generated from the Aether mark by `tools/gen-pwa-icons.sh`.

use axum::Router;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

/// Upstream's manifest, with Aether's name (as the document title writes it) and colours. Icons: the "any" set, and separate maskable 192/512
/// (a full-bleed ground with the mark in the safe zone) instead of upstream's shared `"any maskable"` entries.
const MANIFEST: &str = r##"{
  "id": "/",
  "name": "aether",
  "short_name": "aether",
  "description": "self-hosted music streaming",
  "lang": "en",
  "scope": "/",
  "start_url": "/",
  "orientation": "portrait",
  "theme_color": "#0d1420",
  "background_color": "#0d1420",
  "categories": ["music", "entertainment"],
  "icons": [
    { "src": "assets/icons/icon-48.webp", "type": "image/webp", "sizes": "48x48", "purpose": "any" },
    { "src": "assets/icons/icon-72.webp", "type": "image/webp", "sizes": "72x72", "purpose": "any" },
    { "src": "assets/icons/icon-96.webp", "type": "image/webp", "sizes": "96x96", "purpose": "any" },
    { "src": "assets/icons/icon-128.webp", "type": "image/webp", "sizes": "128x128", "purpose": "any" },
    { "src": "assets/icons/icon-192.webp", "type": "image/webp", "sizes": "192x192", "purpose": "any" },
    { "src": "assets/icons/icon-256.webp", "type": "image/webp", "sizes": "256x256", "purpose": "any" },
    { "src": "assets/icons/icon-512.webp", "type": "image/webp", "sizes": "512x512", "purpose": "any" },
    { "src": "assets/icons/icon-maskable-192.webp", "type": "image/webp", "sizes": "192x192", "purpose": "maskable" },
    { "src": "assets/icons/icon-maskable-512.webp", "type": "image/webp", "sizes": "512x512", "purpose": "maskable" }
  ],
  "shortcuts": [
    { "name": "vibe", "short_name": "vibe", "url": "/vibe", "icons": [{ "src": "assets/icons/icon-96.webp", "sizes": "96x96" }] },
    { "name": "search", "short_name": "search", "url": "/search", "icons": [{ "src": "assets/icons/icon-96.webp", "sizes": "96x96" }] },
    { "name": "library", "short_name": "library", "url": "/collection", "icons": [{ "src": "assets/icons/icon-96.webp", "sizes": "96x96" }] }
  ],
  "display": "standalone",
  "display_override": ["window-controls-overlay", "standalone"]
}
"##;

/// One embedded file: its route, type, caching and bytes.
struct Asset {
    path: &'static str,
    content_type: &'static str,
    cache: &'static str,
    body: &'static [u8],
}

/// Icons change only with a release; an hour like upstream's manifest. The worker must be revalidated on
/// every load so a new one replaces the old.
const HOUR: &str = "public, max-age=3600";
const REVALIDATE: &str = "no-cache";

macro_rules! icon {
    ($path:literal, $file:literal, $type:literal) => {
        Asset {
            path: $path,
            content_type: $type,
            cache: HOUR,
            body: include_bytes!(concat!("../assets/pwa/", $file)),
        }
    };
}

const ASSETS: &[Asset] = &[
    Asset {
        path: "/manifest.webmanifest",
        content_type: "application/manifest+json",
        cache: HOUR,
        body: MANIFEST.as_bytes(),
    },
    Asset {
        path: "/sw.js",
        content_type: "application/javascript; charset=utf-8",
        cache: REVALIDATE,
        body: include_bytes!("../assets/pwa/sw.js"),
    },
    // aether-web's page scripts in one file, so pages call them instead of `eval` (CSP without
    // 'unsafe-eval'). Revalidated like the worker: a release replaces them at once.
    Asset {
        path: "/aether.js",
        content_type: "application/javascript; charset=utf-8",
        cache: REVALIDATE,
        body: concat!(
            include_str!("../../aether-web/src/bridge.js"),
            include_str!("../../aether-web/src/pages/tint.js"),
            include_str!("../../aether-web/src/pages/progress.js"),
            include_str!("../../aether-web/src/pages/vibe/vibe3d.js"),
        )
        .as_bytes(),
    },
    Asset {
        path: "/offline.html",
        content_type: "text/html; charset=utf-8",
        cache: REVALIDATE,
        body: include_bytes!("../assets/pwa/offline.html"),
    },
    icon!("/favicon.ico", "favicon.ico", "image/x-icon"),
    icon!(
        "/assets/images/apple-touch-icon.png",
        "apple-touch-icon.png",
        "image/png"
    ),
    icon!("/assets/icons/icon-48.webp", "icon-48.webp", "image/webp"),
    icon!("/assets/icons/icon-72.webp", "icon-72.webp", "image/webp"),
    icon!("/assets/icons/icon-96.webp", "icon-96.webp", "image/webp"),
    icon!("/assets/icons/icon-128.webp", "icon-128.webp", "image/webp"),
    icon!("/assets/icons/icon-192.webp", "icon-192.webp", "image/webp"),
    icon!("/assets/icons/icon-256.webp", "icon-256.webp", "image/webp"),
    icon!("/assets/icons/icon-512.webp", "icon-512.webp", "image/webp"),
    icon!(
        "/assets/icons/icon-maskable-192.webp",
        "icon-maskable-192.webp",
        "image/webp"
    ),
    icon!(
        "/assets/icons/icon-maskable-512.webp",
        "icon-maskable-512.webp",
        "image/webp"
    ),
];

fn respond(asset: &'static Asset) -> Response {
    (
        [
            (header::CONTENT_TYPE, asset.content_type),
            (header::CACHE_CONTROL, asset.cache),
        ],
        asset.body,
    )
        .into_response()
}

/// `GET` (and `HEAD`) for every file above.
pub fn router<S: Clone + Send + Sync + 'static>() -> Router<S> {
    ASSETS.iter().fold(Router::new(), |router, asset| {
        router.route(asset.path, get(move || async move { respond(asset) }))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::{Body, to_bytes};
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt;

    async fn get_path(path: &str) -> (StatusCode, String, String, Vec<u8>) {
        let response = router::<()>()
            .oneshot(Request::get(path).body(Body::empty()).unwrap())
            .await
            .unwrap();
        let header = |name| {
            response
                .headers()
                .get(name)
                .map(|v: &axum::http::HeaderValue| v.to_str().unwrap().to_owned())
                .unwrap_or_default()
        };
        let (status, kind, cache) = (
            response.status(),
            header(header::CONTENT_TYPE),
            header(header::CACHE_CONTROL),
        );
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        (status, kind, cache, body.to_vec())
    }

    #[tokio::test]
    async fn every_manifest_icon_is_served_as_a_webp() {
        let manifest: serde_json::Value = serde_json::from_str(MANIFEST).unwrap();
        let mut srcs: Vec<String> = manifest["icons"]
            .as_array()
            .unwrap()
            .iter()
            .chain(
                manifest["shortcuts"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .flat_map(|s| s["icons"].as_array().unwrap()),
            )
            .map(|i| format!("/{}", i["src"].as_str().unwrap()))
            .collect();
        srcs.dedup();
        for src in srcs {
            let (status, kind, _, body) = get_path(&src).await;
            assert_eq!(status, StatusCode::OK, "{src}");
            assert_eq!(kind, "image/webp", "{src}");
            assert_eq!(&body[..4], b"RIFF", "{src}");
            assert_eq!(&body[8..12], b"WEBP", "{src}");
        }
    }

    #[tokio::test]
    async fn the_manifest_names_aether_and_installs_standalone() {
        let (status, kind, cache, body) = get_path("/manifest.webmanifest").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(kind, "application/manifest+json");
        assert_eq!(cache, HOUR);
        let m: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(m["name"], "aether");
        assert_eq!(m["display"], "standalone");
        assert_eq!(m["start_url"], "/");
        assert!(
            m["icons"]
                .as_array()
                .unwrap()
                .iter()
                .any(|i| i["purpose"] == "maskable")
        );
    }

    #[tokio::test]
    async fn favicon_worker_offline_page_and_touch_icon() {
        let (status, kind, _, body) = get_path("/favicon.ico").await;
        assert_eq!((status, kind.as_str()), (StatusCode::OK, "image/x-icon"));
        assert_eq!(&body[..4], &[0, 0, 1, 0], "an ICO header");
        let (status, kind, cache, body) = get_path("/sw.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(kind.starts_with("application/javascript"));
        assert_eq!(cache, REVALIDATE);
        let sw = String::from_utf8(body).unwrap();
        assert!(sw.contains(r"\/api\/library\/cover-art") && sw.contains("'/offline.html'"));
        let (status, kind, cache, body) = get_path("/aether.js").await;
        assert_eq!(status, StatusCode::OK);
        assert!(kind.starts_with("application/javascript"));
        assert_eq!(cache, REVALIDATE);
        let page = String::from_utf8(body).unwrap();
        for global in [
            "window.aether =",
            "window.aetherTint",
            "window.aetherOpenProgress",
            "window.aetherVibe3d",
        ] {
            assert!(page.contains(global), "{global}");
        }
        assert!(
            !page.contains("eval("),
            "the bridge never runs strings as code"
        );
        let (status, kind, _, body) = get_path("/offline.html").await;
        assert_eq!(status, StatusCode::OK);
        assert!(kind.starts_with("text/html"));
        assert!(String::from_utf8(body).unwrap().contains("You're offline"));
        let (status, kind, _, body) = get_path("/assets/images/apple-touch-icon.png").await;
        assert_eq!((status, kind.as_str()), (StatusCode::OK, "image/png"));
        assert_eq!(&body[1..4], b"PNG");
    }
}
