//! The root component: routing, the auth guard and the page frame.
//!
//! Login and setup are bare pages; every other route is drawn inside the signed-in shell (`shell::frame`),
//! which keeps the `<audio>` and the player bars alive while the page inside it changes. The shell depends
//! on the route only, never on the session, so the server renders the same frame the browser ends up with
//! (a visitor without a session is sent to /login after hydration).

use std::rc::Rc;

use vertigo::router::Router;
use vertigo::{Computed, DomNode, Reactive, Value, bind, dom, get_driver};

use crate::api::client::ApiClient;
use crate::auth::{BrowserStorage, Session, effective_route};
use crate::brand::{DOCUMENT_TITLE, favicon_href};
use crate::pages;
use crate::player::Player;
use crate::prefs::Prefs;
use crate::route::Route;
use crate::shell;
use crate::style::stylesheet;
use crate::ui::{Ctx, Refine};

/// The service worker's cover cache (`IMAGE_CACHE_NAME` in `sw.js`). Its keys drop the token,
/// so it is emptied when the person or profile changes (audit F-7).
pub(crate) const COVER_CACHE: &str = "aether-images-v1";

/// Empties the cover cache, then opens `url`; without the Cache API it just opens `url`.
pub(crate) fn forget_covers_then_open(url: &str) {
    crate::ui::bridge(
        "forgetCoversThenOpen",
        vec![crate::ui::js(COVER_CACHE), crate::ui::js(url)],
    );
}

pub fn render() -> DomNode {
    let session = Session::new(Rc::new(BrowserStorage));
    let router: Router<Route> = Router::new_history_router();
    // A 401 from any call drops the session; the guard below then shows /login. The refresh
    // cookie then gets one try (at most once a minute): an expired access token of a live sign-in
    // comes back at once.
    let last_resume = Rc::new(std::cell::Cell::new(i64::MIN));
    let client = ApiClient::new(
        session.token(),
        bind!(session, last_resume, || {
            session.clear();
            let now = (get_driver().utc_now() / 1000) as i64;
            if now.saturating_sub(last_resume.get()) >= 60 && session.has_record() {
                last_resume.set(now);
                get_driver().spawn(bind!(session, async move {
                    if let Some(token) = crate::api::client::refresh_from_cookie().await {
                        session.sign_in(&token);
                    }
                }));
            }
        }),
    )
    .with_media(session.clone());
    let player = Player::new(client.clone(), session.clone());
    let ctx = Ctx {
        client,
        session: session.clone(),
        router: router.clone(),
        player: player.clone(),
        refresh: Value::new(0),
        playlists_rev: Value::new(0),
        profiles_rev: Value::new(0),
        crumbs: crate::breadcrumbs::tail(),
        query: Value::new(String::new()),
        refine: Value::new(Refine::default()),
        refine_open: Value::new(false),
        menu_open: Value::new(false),
        toast: Value::new(None),
        vibe: Default::default(),
        home: Default::default(),
        moods: Default::default(),
        alerts: Default::default(),
        me: Default::default(),
        prefs: Prefs::new(Rc::new(BrowserStorage), Prefs::browser_tag()),
        favorites: Default::default(),
    };

    // Upstream `ServiceWorkerRegistration`: the worker caches cover art and shows the offline page. Browsers
    // without one, or an insecure origin, simply go on without it.
    if get_driver().is_browser() {
        crate::ui::bridge("registerWorker", Vec::new());
    }

    // Media URLs carry a stream token (D-389): every request makes sure of it, and this keeps it
    // renewed while the page sits idle (playing, say).
    if get_driver().is_browser() {
        get_driver().spawn(bind!(session, async move {
            loop {
                session.ensure_media().await;
                get_driver().sleep(60_000).await;
            }
        }));
    }

    // The access token is renewed through the refresh cookie before it expires (audit A-6); a page
    // opened without one (or after a 401) tries the cookie once, which resumes a live sign-in.
    if get_driver().is_browser() {
        get_driver().spawn(bind!(session, async move {
            let mut first = true;
            loop {
                let now = (get_driver().utc_now() / 1000) as i64;
                let renew = match session.current_token() {
                    // A record without a usable token (it got a 401 before this reload).
                    None => first && session.has_record(),
                    Some(token) => {
                        crate::auth::should_renew(crate::auth::token_expires_at(&token), now)
                    }
                };
                if renew && let Some(token) = crate::api::client::refresh_from_cookie().await {
                    session.sign_in(&token);
                }
                first = false;
                get_driver().sleep(10 * 60_000).await;
            }
        }));
    }

    // Profile interface preferences follow the session (D-287): signing in or out starts a new
    // preference generation (dropping the previous profile's look at once) and loads the new profile's
    // settings. The client fences answers of an old token; `apply_profile` fences the generation too.
    if get_driver().is_browser() {
        let last = std::rc::Rc::new(std::cell::Cell::new(None::<bool>));
        let follow = session
            .token()
            .subscribe(bind!(ctx, last, |token: Option<String>| {
                // A renewed token is the same sign-in: the look stays as it is.
                if !starts_session(last.replace(Some(token.is_some())), token.is_some()) {
                    return;
                }
                // Writes are not allowed inside a subscription: defer them.
                get_driver().spawn(bind!(ctx, async move {
                    let generation = ctx.prefs.begin_session(token.is_some());
                    if token.is_none() {
                        crate::equalizer::apply(None);
                        return;
                    }
                    match ctx
                        .client
                        .get::<aether_api_types::settings::UserSettings>("/api/settings")
                        .await
                    {
                        Ok(s) => {
                            ctx.prefs.apply_profile(
                                generation,
                                s.ui_locale.as_deref(),
                                s.ui_theme.as_deref(),
                            );
                        }
                        // A failed read keeps the device/browser fallback and unlocks the selectors;
                        // a 401 already signs out.
                        Err(_) => {
                            ctx.prefs.load_failed(generation);
                        }
                    }
                    // The profile's equalizer (D-418); a failed read plays flat.
                    let eq = ctx
                        .client
                        .get::<aether_api_types::equalizer::Equalizer>(crate::equalizer::PATH)
                        .await
                        .ok();
                    crate::equalizer::apply(eq.as_ref());
                }));
            }));
        // The root lives as long as the page; keep its subscription for that long.
        std::mem::forget(follow);
    }

    // (requested, effective). On the server there is no session: the requested route is rendered.
    let routes: Computed<(Route, Route)> = {
        let (router, token) = (router.clone(), session.token());
        Computed::from(move |c| {
            let requested = router.get(c);
            let effective = if get_driver().is_browser() {
                effective_route(&requested, token.get(c).is_some())
            } else {
                requested.clone()
            };
            (requested, effective)
        })
    };
    // The shell is rebuilt only when switching between a bare page and an app page, not on every navigation.
    let bare: Computed<bool> = routes.map(|(_, effective)| {
        matches!(
            effective,
            Route::Login | Route::Setup | Route::Onboarding | Route::Sync | Route::Profiles
        )
    });

    // (redirect, page): a page is rebuilt only when it changes, not when only its own state in the
    // URL does (`/vibe` <-> `/vibe?track=`, see `Route::page`).
    let pages: Computed<(Option<String>, Route)> = routes.map(|(requested, effective)| {
        let redirect = (requested != effective).then(|| effective.to_string());
        (redirect, effective.page())
    });
    let page = bind!(ctx, pages, || -> DomNode {
        pages.render_value(bind!(ctx, |(redirect, page): (Option<String>, Route)| {
            if let Some(url) = redirect {
                get_driver().spawn(async move { get_driver().history_replace(&url) });
            }
            match page {
                Route::Login => pages::login::render(&ctx),
                Route::Setup => pages::onboarding::render(&ctx),
                Route::Onboarding => pages::onboarding::integrations(&ctx),
                Route::Sync => pages::sync::render(&ctx),
                Route::Profiles => pages::profiles::render(&ctx),
                Route::Home => pages::home::render(&ctx),
                Route::Artists => pages::artists::render(&ctx),
                Route::Albums { artist } => pages::albums::render(&ctx, artist),
                Route::Tracks { album } => pages::tracks::render(&ctx, album),
                Route::Search => pages::search::render(&ctx),
                Route::Playlists => pages::playlists::list::render(&ctx),
                Route::Playlist { id } => pages::playlists::detail::render(&ctx, id),
                Route::Settings => pages::settings::render(&ctx),
                Route::Podcasts => pages::podcasts::home(&ctx),
                Route::PodcastShow { id } => pages::podcasts::show(&ctx, id),
                Route::PodcastPreview { itunes_id } => pages::podcasts::preview(&ctx, itunes_id),
                Route::PodcastCategory { id } => pages::podcasts::category(&ctx, id),
                Route::Vibe { .. } => pages::vibe::render(&ctx),
                Route::Radio => pages::radio::render(&ctx),
                Route::Stats => pages::stats::render(&ctx),
                Route::Soulseek => pages::soulseek::render(&ctx),
                Route::Identification { .. } => pages::identification::render(&ctx),
                Route::Organizer => pages::organizer::render(&ctx),
                Route::Duplicates => pages::duplicates::render(&ctx),
                Route::LibraryHealth => pages::library_health::render(&ctx),
                Route::Mix { id } => pages::mixes::mix_page(&ctx, id),
                Route::Album { id } => pages::album::render(&ctx, id),
                Route::Artist { id } => pages::artist::render(&ctx, id),
                Route::DiscoverArtist { mbid } => pages::discover_artist::render(&ctx, mbid),
                Route::DiscoverAlbum { mbid } => pages::discover_album::render(&ctx, mbid),
                Route::Changelog => pages::changelog::render(&ctx.prefs, &ctx.client),
                Route::NotFound => pages::not_found(&ctx.prefs),
            }
        }))
    });

    let body = bare.render_value(bind!(ctx, page, |bare: bool| {
        if bare {
            ctx.player.stop();
            page()
        } else {
            shell::frame(&ctx, page())
        }
    }));

    let lang = ctx.prefs.locale.to_computed().map(|l| l.id().to_owned());
    let data_theme = ctx.prefs.theme.to_computed().map(|t| t.id().to_owned());
    let title = {
        let (crumbs, locale) = (ctx.crumbs.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            crate::breadcrumbs::title(&routes.get(c).1, &crumbs.get(c), locale.get(c))
        })
    };
    // The browser chrome follows the selected theme's page ground.
    let theme_color = ctx
        .prefs
        .theme
        .to_computed()
        .map(|t| t.swatch().0.to_owned());
    dom! {
        <html lang={lang} data-theme={data_theme}>
            <head>
                <meta charset="utf-8" />
                <meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover" />
                <meta name="theme-color" content={theme_color} />
                <title>{title}</title>
                <link rel="icon" type="image/svg+xml" href={favicon_href()} />
                // Upstream `metadata`: the installable app (manifest, iOS home-screen icon and standalone mode).
                <link rel="manifest" href="/manifest.webmanifest" />
                <link rel="apple-touch-icon" sizes="180x180" href="/assets/images/apple-touch-icon.png" />
                <meta name="apple-mobile-web-app-capable" content="yes" />
                <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent" />
                <meta name="apple-mobile-web-app-title" content={DOCUMENT_TITLE} />
                <style>{stylesheet()}</style>
                // The page's bridge scripts (`bridge.js`, tint, progress, vibe map): no `eval`.
                <script src="/aether.js"></script>
            </head>
            <body class="antialiased">
                {body}
            </body>
        </html>
    }
}

/// Whether a token change (`last` signed-in state, `None` before the first) starts a new session
/// state for the profile preferences: signing in or out does, a renewal does not.
fn starts_session(last: Option<bool>, signed_in: bool) -> bool {
    last != Some(signed_in)
}

#[cfg(test)]
mod session_tests {
    #[test]
    fn a_renewed_token_keeps_the_look() {
        use super::starts_session;
        assert!(starts_session(None, true), "first sign-in");
        assert!(starts_session(None, false), "first state, signed out");
        assert!(!starts_session(Some(true), true), "renewal");
        assert!(!starts_session(Some(false), false));
        assert!(starts_session(Some(true), false), "sign-out");
        assert!(starts_session(Some(false), true), "sign-in");
    }
}

#[cfg(test)]
mod cover_cache_tests {
    #[test]
    fn the_cover_cache_name_matches_the_service_worker() {
        let sw = include_str!("../../aether-server/assets/pwa/sw.js");
        assert!(
            sw.contains(&format!("IMAGE_CACHE_NAME = '{}'", super::COVER_CACHE)),
            "sw.js renamed its image cache"
        );
    }
}
