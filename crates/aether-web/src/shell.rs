//! The signed-in shell: top bar, sidebar, side panel, bottom navigation, mobile drawer and the player bars,
//! built from the legacy `AuthenticatedLayout` markup. One DOM serves every viewport: desktop (above 1024px)
//! shows the top bar, sidebar, side-panel rail and the player bar; tablet and phone (1024px and below) show
//! the compact top bar, the drawer, the bottom navigation and the floating mini player. The switch is pure
//! CSS (`tablet:` / `min-[1025px]:`), so the server-rendered markup is the final layout.

use std::rc::Rc;

use aether_api_types::library::{ScanStarted, ScanStatus};
use aether_api_types::playlists::PlaylistListEntry;
use vertigo::{Computed, DomNode, Reactive, Resource, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::brand::PRODUCT_NAME;
use crate::i18n::{Locale, Msg, track_count};
use crate::icons::icon;
use crate::prefs::Prefs;
use crate::route::Route;
use crate::shortcuts::{Focus, Press, prevents_default, shortcut};
use crate::style::BRAND_GRADIENT;
use crate::ui::{Ctx, flag, flag_now};
use crate::whats_new::{self, WhatsNew};

/// Polls a scan job once a second for at most this many seconds.
const SCAN_POLL_SECS: u32 = 600;

/// The logo mark at `size` px.
pub fn aether_mark(size: u32, class: &'static str) -> DomNode {
    let style = format!("width: {size}px; height: {size}px; background: {BRAND_GRADIENT};");
    dom! { <span role="img" aria-label={PRODUCT_NAME} class={class} style={style}></span> }
}

/// The collection item is lit on the artists, albums and tracks pages and on a mix's page (upstream
/// `NAV.collection.match` includes `/mix`).
fn is_collection(route: &Route) -> bool {
    matches!(
        route,
        Route::Artists
            | Route::Albums { .. }
            | Route::Tracks { .. }
            | Route::Album { .. }
            | Route::Artist { .. }
            | Route::Mix { .. }
    )
}

fn is_podcasts(route: &Route) -> bool {
    matches!(
        route,
        Route::Podcasts
            | Route::PodcastShow { .. }
            | Route::PodcastPreview { .. }
            | Route::PodcastCategory { .. }
    )
}

fn is_playlists(route: &Route) -> bool {
    matches!(route, Route::Playlists | Route::Playlist { .. })
}

fn is_vibe(route: &Route) -> bool {
    matches!(route, Route::Vibe { .. })
}

fn is_radio(route: &Route) -> bool {
    *route == Route::Radio
}

/// The player's "match this vibe" (upstream `VibeToggleButton`): shown only while the server reports
/// `vibeEmbeddings`, disabled without a library track. It opens the vibe page on the current track's
/// matches instead of replacing the queue at once (D-250); the page's "Match Vibe" does that.
fn vibe_button(ctx: &Ctx) -> DomNode {
    let enabled = load(bind!(ctx, async move {
        crate::api::vibe::features(&ctx.client).await
    }))
    .map(|state| matches!(state, Resource::Ready(f) if f.vibe_embeddings));
    let current = ctx.player.current();
    let state = Computed::from(move |c| (enabled.get(c), current.get(c).map(|item| item.id)));
    state.render_value(bind!(ctx, |(on, current): (bool, Option<String>)| {
        if !on {
            return dom! { <span /> };
        }
        let track = current.filter(|id| crate::player::episode_ids(id).is_none());
        let class = if track.is_some() {
            "transition-all duration-200 hover:scale-110 text-[var(--text-secondary)] hover:text-brand"
        } else {
            "transition-all duration-200 text-[var(--text-muted)] cursor-not-allowed"
        };
        let disabled = flag_now(track.is_none());
        let open = bind!(ctx, |_| {
            if let Some(id) = &track {
                ctx.router.set(Route::Vibe { track: Some(id.clone()) });
            }
        });
        dom! {
            <button class={class} disabled={disabled} on_click={open}
                aria-label={ctx.prefs.text(Msg::MatchThisVibe)} title={ctx.prefs.text(Msg::MatchThisVibeHint)}>
                {icon("audio-waveform", "w-4 h-4")}
            </button>
        }
    }))
}

/// The global playback shortcuts (upstream `useKeyboardShortcuts`): a document-wide key listener that
/// lives as long as the signed-in frame. Keys typed into fields are left alone.
fn shortcut_listener(ctx: &Ctx) -> DomNode {
    let player = ctx.player.clone();
    vertigo::DomElement::new("span")
        .attr_static("hidden", "")
        .hook_key_down(move |event: vertigo::KeyDownEvent| {
            let (tag, editable, role) = focused_element();
            let press = Press {
                key: &event.key,
                shift: event.shift_key,
                ctrl: event.ctrl_key,
                alt: event.alt_key,
                meta: event.meta_key,
            };
            let focus = Focus {
                tag: &tag,
                editable,
                role: &role,
            };
            match shortcut(&press, &focus, player.is_episode()) {
                Some(action) if player.apply_shortcut(action) => prevents_default(&event.key),
                _ => false,
            }
        })
        .into()
}

/// The focused element's tag name, `isContentEditable` and `role` (the body when nothing has focus).
fn focused_element() -> (String, bool, String) {
    let found = get_driver()
        .dom_access()
        .root("window")
        .call(
            "eval",
            vec![vertigo::JsJson::String(
                "(() => { const e = document.activeElement; return e ? [e.tagName, e.isContentEditable === true, e.getAttribute('role') || ''] : ['BODY', false, '']; })()".to_owned(),
            )],
        )
        .fetch();
    match found {
        vertigo::JsJson::List(items) => match items.as_slice() {
            [
                vertigo::JsJson::String(tag),
                editable,
                vertigo::JsJson::String(role),
            ] => (
                tag.clone(),
                matches!(editable, vertigo::JsJson::True),
                role.clone(),
            ),
            _ => ("BODY".to_owned(), false, String::new()),
        },
        _ => ("BODY".to_owned(), false, String::new()),
    }
}

/// The current route as a computed value.
fn route_of(ctx: &Ctx) -> Computed<Route> {
    let router = ctx.router.clone();
    Computed::from(move |c| router.get(c))
}

/// The whole signed-in frame around `page`.
pub fn frame(ctx: &Ctx, page: DomNode) -> DomNode {
    crate::alerts::start(ctx);
    let route = route_of(ctx);
    let panel_open = Value::new(false);
    // The phone / tablet queue sheet, and the clear-queue dialog both queue views open.
    let sheet_open = Value::new(false);
    let full_open = Value::new(false);
    let clearing = Value::new(false);
    // What's new is read once per signed-in frame; the page behind its window is inert while it shows.
    let wn = WhatsNew::default();
    wn.start(ctx);
    let actions = wn.actions(ctx);
    let open_whats_new: Rc<dyn Fn()> = Rc::new(bind!(ctx, wn, || wn.chip_click(&ctx)));
    let inert = {
        let (news, full) = (wn.is_shown(), full_open.clone());
        flag(Computed::from(move |c| news.get(c) || full.get(c)))
    };
    let toast = ctx.toast.to_computed().render_value(|t| match t {
        Some((_, message)) => dom! {
            <div role="status" class="whitespace-pre-line fixed top-20 right-4 z-(--z-dropdown) max-w-sm rounded-lg border border-white/10 bg-[var(--bg-hover)] px-4 py-3 text-sm text-white shadow-lg">
                {message}
            </div>
        },
        None => dom! { <span /> },
    });
    dom! {
        <div class="h-screen bg-black overflow-hidden flex flex-col pt-16 tablet:pt-0">
            <div class="contents" inert={inert}>
            <a href="#main-content" class="sr-only focus:not-sr-only focus:absolute focus:top-4 focus:left-4 focus:z-(--z-panel) focus:px-4 focus:py-2 focus:bg-white focus:text-black focus:rounded-lg focus:font-medium">{ctx.prefs.text(Msg::SkipToContent)}</a>
            {ctx.player.audio_view()}
            {ctx.player.media_bridge(ctx.prefs.locale.to_computed())}
            {shortcut_listener(ctx)}
            {top_bar_desktop(ctx, route.clone(), version_chip(&ctx.prefs, &wn, open_whats_new.clone()))}
            {top_bar_mobile(ctx, route.clone())}
            {crate::alerts::panel(ctx)}
            {drawer(ctx, &wn, open_whats_new)}
            <div class="flex-1 flex gap-2 p-2 pt-0 overflow-hidden tablet:contents">
                {sidebar(ctx, route.clone())}
                <main id="main-content" tabindex="-1"
                    class="flex-1 bg-gradient-to-b from-(--bg-hover) via-black to-black rounded-lg overflow-y-auto relative focus:outline-none tablet:mx-2 tablet:mt-[var(--topbar-h)] tablet:mb-[var(--nav-h)]">
                    <div class="fixed inset-0 pointer-events-none z-0 overflow-hidden" style="will-change: auto; transform: translateZ(0px);">
                        <div class="absolute inset-0 bg-gradient-to-t from-purple-950/15 via-purple-950/5 to-transparent"></div>
                        <div class="absolute inset-0 bg-gradient-to-t from-black/40 via-black/10 to-transparent"></div>
                    </div>
                    <div class="tablet:h-full">{page}</div>
                </main>
                {side_panel(ctx, panel_open, clearing.clone())}
            </div>
            {ctx.player.desktop_bar(vibe_button(ctx), crate::pages::full_player::entry(ctx, full_open.clone()), crate::play_count::play_count_line(ctx, "player-play-count", "mt-0.5"), ctx.prefs.locale.to_computed())}
            {ctx.player.mobile_mini(ctx.prefs.locale.to_computed(), queue_button(ctx, sheet_open.clone()), { let (ctx, full_open) = (ctx.clone(), full_open.clone()); Rc::new(move || crate::pages::full_player::entry(&ctx, full_open.clone())) })}
            {bottom_nav(&ctx.prefs, route)}
            {queue_sheet(ctx, sheet_open, clearing.clone())}
            </div>
            {crate::pages::full_player::overlay(ctx, full_open, clearing.clone())}
            {crate::queue_panel::clear_dialog(ctx, clearing)}
            {whats_new::gate(&ctx.prefs, &wn, &actions)}
            {toast}
        </div>
    }
}

// ---- top bars ---------------------------------------------------------------------------------------------

/// The round Home button beside the search field (upstream `TopBar`): white while on `/`. `compact` is the
/// phone/tablet bar's smaller button.
fn home_link_class(route: &Route, compact: bool) -> &'static str {
    match (*route == Route::Home, compact) {
        (true, true) => {
            "w-11 h-11 rounded-full flex items-center justify-center transition-all duration-200 flex-shrink-0 mr-2 bg-white text-black"
        }
        (true, false) => {
            "w-12 h-12 rounded-full flex items-center justify-center transition-all duration-200 flex-shrink-0 bg-white text-black"
        }
        (false, true) => {
            "w-11 h-11 rounded-full flex items-center justify-center transition-all duration-200 flex-shrink-0 mr-2 bg-[var(--bg-primary)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-white"
        }
        (false, false) => {
            "w-12 h-12 rounded-full flex items-center justify-center transition-all duration-200 flex-shrink-0 bg-[var(--bg-primary)] text-[var(--text-secondary)] hover:bg-[var(--bg-hover)] hover:text-white hover:scale-105"
        }
    }
}

fn siblings(
    data: &aether_api_types::profiles::ProfilesResponse,
) -> Vec<&aether_api_types::profiles::Profile> {
    data.profiles
        .iter()
        .filter(|p| p.id != data.current)
        .collect()
}

fn profile_switcher(ctx: &Ctx) -> DomNode {
    ctx.profiles_rev
        .to_computed()
        .render_value(bind!(ctx, |_rev: u32| { profile_switcher_data(&ctx) }))
}

fn profile_switcher_data(ctx: &Ctx) -> DomNode {
    let busy = Value::new(false);
    let error = Value::new(None);
    let data = load(bind!(ctx, async move {
        crate::api::profiles::list(&ctx.client).await
    }));
    data.render_value(bind!(ctx, busy, error, |state: Resource<Rc<aether_api_types::profiles::ProfilesResponse>>| {
        let Resource::Ready(data) = state else {
            return dom! { <a href={Route::Profiles.to_string()} class="text-sm text-white p-2">{ctx.prefs.text(Msg::Profiles)}</a> };
        };
        let Some(current) = data.profiles.iter().find(|p| p.id == data.current) else {
            return dom! { <a href={Route::Profiles.to_string()}>{ctx.prefs.text(Msg::ChooseProfile)}</a> };
        };
        let picture = crate::pages::profiles::avatar(current);
        let name = current.name.clone();
        let rows: Vec<DomNode> = siblings(&data).iter().map(|p| {
            let picture = crate::pages::profiles::avatar(p);
            let name = p.name.clone();
            let profile = (*p).clone();
            // A locked switch (audit A-1) asks for the PIN or password on the profiles page.
            let locked = aether_api_types::profiles::switch_is_locked(current.kind, p.kind);
            let click = bind!(ctx, busy, error, |_| if locked {
                ctx.router.set(Route::Profiles);
            } else {
                crate::pages::profiles::choose(&ctx, profile.clone(), crate::api::profiles::Unlock::None, busy.clone(), error.clone());
            });
            dom! { <button class="w-full flex items-center gap-3 p-2 rounded-lg hover:bg-white/10 text-left disabled:opacity-50" on_click={click} disabled={flag(busy.to_computed())}>{picture}<span>{name}</span></button> }
        }).collect();
        let manage = if crate::auth::is_main(Some(current)) {
            dom! { <a href={Route::Settings.to_string()} class="block p-2 text-brand hover:underline">{ctx.prefs.text(Msg::ManageProfiles)}</a> }
        } else { dom! { <span /> } };
        let failure = error.render_value(|message| match message {
            Some(message) => dom! { <p role="alert" class="text-danger-light p-2">{message}</p> },
            None => dom! { <span /> },
        });
        let sign_out = bind!(ctx, |_| ctx.sign_out());
        let current_name = current.name.clone();
        let listening = ctx.prefs.format(move |l| crate::i18n::listening_as(l, &current_name));
        dom! {
            <details class="relative ml-2 text-white">
                <summary aria-label={ctx.prefs.text(Msg::SwitchProfile)} class="flex items-center gap-2 cursor-pointer rounded-lg focus:outline-none focus:ring-2 focus:ring-brand">
                    {picture}<span class="max-w-24 truncate text-sm">{name}</span>
                </summary>
                <div class="absolute right-0 top-full mt-2 w-64 p-3 rounded-lg border border-white/10 bg-[var(--bg-primary)] shadow-lg z-(--z-dropdown)">
                    <p class="text-xs text-[var(--text-muted)] p-2">{listening}</p>
                    {..rows}
                    <a href={Route::Profiles.to_string()} class="block p-2 hover:underline">{ctx.prefs.text(Msg::WhoIsListening)}</a>
                    {manage}
                    {failure}
                    <button class="block p-2 text-danger-light hover:underline" on_click={sign_out}>{ctx.prefs.text(Msg::SignOut)}</button>
                </div>
            </details>
        }
    }))
}

/// Resolve administrative UI capabilities from both the account role and current profile.
pub(crate) fn admin_session(ctx: &Ctx) -> Computed<bool> {
    load(bind!(ctx, async move {
        ctx.client
            .get::<aether_api_types::auth::MeResponse>("/api/auth/me")
            .await
    }))
    .map(|state| matches!(state, Resource::Ready(me) if crate::auth::is_admin(&me)))
}

/// Starts a library scan and follows it; the outcome is a toast.
fn start_scan(ctx: &Ctx, scanning: Value<bool>) {
    if vertigo::transaction(|c| scanning.get(c)) {
        return;
    }
    scanning.set(true);
    ctx.notify(ctx.prefs.now(Msg::ScanStarting));
    get_driver().spawn(bind!(ctx, scanning, async move {
        match scan_library(&ctx).await {
            Ok(()) => {
                ctx.notify(ctx.prefs.now(Msg::ScanFinished));
                ctx.refresh.change(|n| *n += 1);
                ctx.playlists_rev.change(|n| *n += 1);
            }
            Err(e) => ctx.notify(e),
        }
        scanning.set(false);
    }));
}

/// `POST /library/scan` (admin), then follow the job until it ends.
async fn scan_library(ctx: &Ctx) -> Result<(), String> {
    let client = &ctx.client;
    let started = client
        .post_empty::<ScanStarted>("/api/library/scan")
        .await
        .map_err(|e| e.message)?;
    let dir = started
        .music_path
        .unwrap_or_else(|| ctx.prefs.now(Msg::TheMusicDirectory));
    ctx.notify(crate::i18n::scanning_dir(ctx.prefs.current(), &dir));
    for _ in 0..SCAN_POLL_SECS {
        get_driver().sleep(1000).await;
        let status = client
            .get::<ScanStatus>(&format!("/api/library/scan/status/{}", started.job_id))
            .await
            .map_err(|e| e.message)?;
        match status.status.as_str() {
            "completed" => return Ok(()),
            "failed" => {
                // The server's reason is shown as received.
                let reason = status
                    .error
                    .unwrap_or_else(|| ctx.prefs.now(Msg::UnknownError));
                return Err(crate::i18n::scan_failed(ctx.prefs.current(), &reason));
            }
            _ => {}
        }
    }
    Err(ctx.prefs.now(Msg::ScanStillRunning))
}

/// Typing in either search box: remember the text and show the results page.
fn on_search_input(ctx: &Ctx, text: String) {
    ctx.query.set(text.clone());
    if !text.trim().is_empty()
        && !matches!(vertigo::transaction(|c| ctx.router.get(c)), Route::Search)
    {
        ctx.router.set(Route::Search);
    }
}

fn on_search_submit(ctx: &Ctx) {
    if !vertigo::transaction(|c| ctx.query.get(c)).trim().is_empty() {
        ctx.router.set(Route::Search);
    }
}

fn top_bar_desktop(ctx: &Ctx, route: Computed<Route>, version_chip: DomNode) -> DomNode {
    let scanning = Value::new(false);
    let admin = admin_session(ctx);
    let scan_disabled = Computed::from(bind!(scanning, admin, |c| {
        scanning.get(c) || !admin.get(c)
    }));
    let scan = bind!(ctx, scanning, |_| start_scan(&ctx, scanning.clone()));

    let on_input = bind!(ctx, |v: String| on_search_input(&ctx, v));
    let on_submit = bind!(ctx, || on_search_submit(&ctx));
    let sync_class = scanning.map(|s| {
        if s {
            "flex items-center gap-2 px-3 h-11 rounded-full transition-all duration-200 text-sm font-medium bg-white/10 text-[var(--text-muted)] cursor-not-allowed"
        } else {
            "flex items-center gap-2 px-3 h-11 rounded-full transition-all duration-200 text-sm font-medium bg-[var(--bg-primary)] text-white hover:bg-white/20"
        }
        .to_owned()
    });
    let spin = scanning.render_value(|s| {
        icon(
            "refresh-cw",
            if s { "w-4 h-4 animate-spin" } else { "w-4 h-4" },
        )
    });
    let settings_class = route.map(|r| {
        if r == Route::Settings {
            "w-11 h-11 rounded-full flex items-center justify-center transition-all duration-200 bg-white text-black"
        } else {
            "w-11 h-11 rounded-full flex items-center justify-center transition-all duration-200 text-[var(--text-secondary)] hover:text-white"
        }
        .to_owned()
    });
    dom! {
        <header class="fixed top-0 left-0 right-0 bg-black flex items-center px-3 z-(--z-header) h-16 tablet:hidden">
            <div class="w-72 flex items-center px-2">
                <a class="flex items-center gap-2 group" href={Route::Home.to_string()}>
                    {aether_mark(32, "aether-mark inline-block shrink-0 group-hover:scale-105 transition-transform")}
                </a>
                {version_chip}
            </div>
            <div class="flex-1 flex items-center justify-center gap-3 max-w-3xl mx-auto">
                <a class={route.map(|r| home_link_class(&r, false).to_owned())} data-testid="top-bar-home"
                    aria-label={ctx.prefs.text(Msg::Home)} title={ctx.prefs.text(Msg::Home)} href={Route::Home.to_string()}>
                    {icon("house", "w-6 h-6")}
                </a>
                <form class="flex-1 max-w-md" on_submit={on_submit}>
                    <div class="relative">
                        {icon("search", "absolute left-4 top-1/2 -translate-y-1/2 w-5 h-5 text-[var(--text-secondary)]")}
                        <input type="text" name="q" value={ctx.query.to_computed()} on_input={on_input}
                            placeholder={ctx.prefs.text(Msg::SearchPlaceholder)} aria-label={ctx.prefs.text(Msg::NavSearch)} autocapitalize="none" autocomplete="off"
                            class="w-full h-12 pl-12 pr-4 bg-[var(--bg-hover)] hover:bg-(--border-subtle) border-2 border-transparent focus:border-white/20 rounded-full text-sm text-white placeholder-gray-400 transition-all duration-200 outline-none" />
                    </div>
                </form>
            </div>
            <div class="w-72 flex items-center justify-end gap-2 px-2">
                {crate::alerts::bell(ctx, false)}
                <button on_click={scan} disabled={flag(scan_disabled)} class={sync_class}
                    aria-label={ctx.prefs.text(Msg::SyncLibrary)} title={ctx.prefs.text(Msg::SyncLibrary)} name="scan">
                    {spin}
                </button>
                <a class={settings_class} aria-label={ctx.prefs.text(Msg::SettingsTitle)} title={ctx.prefs.text(Msg::SettingsTitle)} href={Route::Settings.to_string()}>
                    {icon("settings", "w-5 h-5")}
                </a>
                {profile_switcher(ctx)}
            </div>
        </header>
    }
}

fn top_bar_mobile(ctx: &Ctx, route: Computed<Route>) -> DomNode {
    let on_input = bind!(ctx, |v: String| on_search_input(&ctx, v));
    let on_submit = bind!(ctx, || on_search_submit(&ctx));
    let open_menu = bind!(ctx, |_| ctx.menu_open.set(true));
    dom! {
        <header class="fixed top-0 left-0 right-0 bg-black flex items-center px-3 z-(--z-header) h-[var(--topbar-h)] min-[1025px]:hidden">
            <button class="w-11 h-11 flex items-center justify-center bg-[var(--bg-secondary)] border border-[var(--border-interactive)] rounded-md text-white hover:bg-[var(--bg-tertiary)] transition-colors duration-200 mr-2 flex-shrink-0"
                aria-label={ctx.prefs.text(Msg::OpenMenu)} on_click={open_menu}>
                {icon("menu", "w-5 h-5")}
            </button>
            <a class={route.map(|r| home_link_class(&r, true).to_owned())} data-testid="top-bar-home-compact"
                aria-label={ctx.prefs.text(Msg::Home)} title={ctx.prefs.text(Msg::Home)} href={Route::Home.to_string()}>
                {icon("house", "w-5 h-5")}
            </a>
            <form class="flex-1 min-w-0" on_submit={on_submit}>
                <div class="relative">
                    {icon("search", "absolute left-3 top-1/2 -translate-y-1/2 w-4 h-4 text-[var(--text-secondary)]")}
                    <input type="text" name="q-mobile" value={ctx.query.to_computed()} on_input={on_input}
                        placeholder={ctx.prefs.text(Msg::SearchPlaceholderShort)} aria-label={ctx.prefs.text(Msg::NavSearch)} autocapitalize="none" autocomplete="off"
                        class="w-full h-11 pl-10 pr-3 bg-[var(--bg-hover)] hover:bg-(--border-subtle) border-2 border-transparent focus:border-white/20 rounded-full text-sm text-white placeholder-gray-400 transition-all duration-200 outline-none" />
                </div>
            </form>
            {crate::alerts::bell(ctx, true)}
            {profile_switcher(ctx)}
        </header>
    }
}

// ---- sidebar ------------------------------------------------------------------------------------------------

const NAV_ACTIVE: &str = "flex items-center gap-3 py-2.5 px-2 border-l-2 transition-all duration-200 group relative bg-[var(--bg-primary)] border-brand text-white";
const NAV_IDLE: &str = "flex items-center gap-3 py-2.5 px-2 border-l-2 transition-all duration-200 group relative border-transparent text-[var(--text-muted)] hover:text-white hover:bg-white/5 hover:border-white/20";

fn nav_item(
    href: String,
    number: &'static str,
    label: Computed<String>,
    active: Computed<bool>,
) -> DomNode {
    let class = active.map(|a| if a { NAV_ACTIVE } else { NAV_IDLE }.to_owned());
    let number_class = active.map(|a| {
        if a {
            "w-6 text-xs tabular-nums font-semibold text-center shrink-0 transition-colors duration-200 text-brand"
        } else {
            "w-6 text-xs tabular-nums font-semibold text-center shrink-0 transition-colors duration-200 text-[var(--text-muted)] group-hover:text-[var(--text-secondary)]"
        }
        .to_owned()
    });
    let divider_class = active.map(|a| {
        if a {
            "w-px h-4 shrink-0 bg-brand/30"
        } else {
            "w-px h-4 shrink-0 bg-white/10 group-hover:bg-white/20"
        }
        .to_owned()
    });
    let label_class = active.map(|a| {
        if a {
            "font-bold text-sm tracking-tight text-white"
        } else {
            "font-bold text-sm tracking-tight group-hover:text-white"
        }
        .to_owned()
    });
    dom! {
        <a class={class} href={href} aria-label={label.clone()}>
            <span class={number_class}>{number}</span>
            <div class={divider_class}></div>
            <span class={label_class}>{label}</span>
        </a>
    }
}

fn sidebar(ctx: &Ctx, route: Computed<Route>) -> DomNode {
    let prefs = &ctx.prefs;
    let collection = nav_item(
        Route::Artists.to_string(),
        "01",
        prefs.text(Msg::NavCollection),
        route.map(|r| is_collection(&r)),
    );
    // Upstream's rail lists radio right after collection (`primaryNavigation`).
    let radio_nav = nav_item(
        Route::Radio.to_string(),
        "02",
        prefs.text(Msg::NavRadio),
        route.map(|r| is_radio(&r)),
    );
    let search = nav_item(
        Route::Search.to_string(),
        "03",
        prefs.text(Msg::NavSearch),
        route.map(|r| r == Route::Search),
    );
    let playlists_nav = nav_item(
        Route::Playlists.to_string(),
        "04",
        prefs.text(Msg::NavPlaylists),
        route.map(|r| is_playlists(&r)),
    );
    let podcasts_nav = nav_item(
        Route::Podcasts.to_string(),
        "05",
        prefs.text(Msg::NavPodcasts),
        route.map(|r| is_podcasts(&r)),
    );
    let vibe_nav = nav_item(
        Route::Vibe { track: None }.to_string(),
        "06",
        prefs.text(Msg::NavVibe),
        route.map(|r| is_vibe(&r)),
    );
    // Administration-only: the Soulseek page (its controls also need the server's capability).
    let soulseek_nav = admin_session(ctx).render_value(bind!(ctx, route, |admin: bool| {
        if admin {
            nav_item(
                Route::Soulseek.to_string(),
                "07",
                ctx.prefs.text(Msg::NavSoulseek),
                route.map(|r| r == Route::Soulseek),
            )
        } else {
            dom! { <span class="hidden" /> }
        }
    }));
    let stats_nav = nav_item(
        Route::Stats.to_string(),
        "08",
        prefs.text(Msg::NavStats),
        route.map(|r| r == Route::Stats),
    );
    let stack = playlist_stack(ctx, route);
    dom! {
        <aside class="w-64 bg-[var(--bg-primary)] flex flex-col overflow-hidden relative z-(--z-raised) rounded-lg tablet:hidden">
            <nav class="pt-6 px-3" role="navigation" aria-label={prefs.text(Msg::MainNavigation)}>
                <div class="mb-3 flex items-center gap-2 px-2">
                    <div class="w-1.5 h-1.5 bg-brand rounded-full"></div>
                    <span class="t-eyebrow">{prefs.text(Msg::NavigationIndex)}</span>
                </div>
                <div class="space-y-0.5">
                    {collection}
                    {radio_nav}
                    {search}
                    {playlists_nav}
                    {podcasts_nav}
                    {vibe_nav}
                    {soulseek_nav}
                    {stats_nav}
                </div>
                <div class="mt-4 mb-4 border-t-2 border-white/10"></div>
            </nav>
            {stack}
        </aside>
    }
}

fn playlist_stack(ctx: &Ctx, route: Computed<Route>) -> DomNode {
    let list = ctx
        .playlists_rev
        .to_computed()
        .render_value(bind!(ctx, route, |_rev: u32| {
            let resource = load(bind!(ctx, async move {
                ctx.client
                    .get::<Vec<PlaylistListEntry>>("/api/playlists?limit=100")
                    .await
            }));
            let locale = ctx.prefs.locale.to_computed();
            resource.render_value(bind!(route, locale, |state: Resource<
                Rc<Vec<PlaylistListEntry>>,
            >| {
                let Resource::Ready(lists) = state else {
                    return dom! { <span /> };
                };
                let items: Vec<DomNode> = lists
                    .iter()
                    .filter(|p| !p.summary.is_hidden)
                    .enumerate()
                    .map(|(i, p)| playlist_link(&route, &locale, i, p))
                    .collect();
                dom! { <div class="flex-1 overflow-y-auto space-y-0.5 px-3">{..items}</div> }
            }))
        }));
    dom! {
        <div class="flex-1 overflow-hidden flex flex-col">
            <div class="mb-3 flex items-center justify-between px-3">
                <div class="flex items-center gap-2 px-2">
                    <div class="w-1.5 h-1.5 bg-type-track rounded-full"></div>
                    <a class="group/link" href={Route::Playlists.to_string()}>
                        <span class="text-xs font-medium text-[var(--text-muted)] group-hover/link:text-brand transition-colors">{ctx.prefs.text(Msg::PlaylistStack)}</span>
                    </a>
                </div>
                <div class="relative">
                    <a class="w-6 h-6 flex items-center justify-center bg-[var(--bg-primary)] border-2 border-white/10 text-[var(--text-muted)] hover:text-brand hover:border-brand/50 hover:bg-brand/5 transition-all duration-200"
                        aria-label={ctx.prefs.text(Msg::CreatePlaylist)} title={ctx.prefs.text(Msg::CreatePlaylist)} href={Route::Playlists.to_string()}>
                        {icon("plus", "w-3.5 h-3.5")}
                    </a>
                </div>
            </div>
            {list}
        </div>
    }
}

fn playlist_link(
    route: &Computed<Route>,
    locale: &Computed<Locale>,
    index: usize,
    p: &PlaylistListEntry,
) -> DomNode {
    let id = p.summary.playlist.id.to_string();
    let current = id.clone();
    let active = route.map(move |r| matches!(&r, Route::Playlist { id } if *id == current));
    let class = active.map(|a| {
        if a {
            "flex items-center gap-3 py-2 px-2 border-l-2 transition-all duration-200 group border-brand bg-[var(--bg-primary)] text-white"
        } else {
            "flex items-center gap-3 py-2 px-2 border-l-2 transition-all duration-200 group border-transparent text-[var(--text-muted)] hover:text-white hover:bg-white/5 hover:border-white/20"
        }
        .to_owned()
    });
    let number = format!("{:02}", index + 1);
    let name = p.summary.playlist.name.clone();
    let tracks = p.summary.track_count;
    let count = locale.map(move |l| track_count(l, tracks));
    dom! {
        <a class={class} href={Route::Playlist { id }.to_string()}>
            <span class="w-5 t-meta font-semibold text-center shrink-0 transition-colors duration-200 text-[var(--text-muted)] group-hover:text-[var(--text-secondary)]">{number}</span>
            <div class="flex-1 min-w-0">
                <div class="flex items-center gap-1.5">
                    <div class="text-xs font-semibold tracking-tight truncate transition-colors duration-200 group-hover:text-white">{name}</div>
                </div>
                <div class="t-meta truncate mt-0.5 transition-colors duration-200 group-hover:text-[var(--text-secondary)]">{count}</div>
            </div>
        </a>
    }
}

// ---- side panel (queue) --------------------------------------------------------------------------------------

/// The number of entries after the playing one, for the panel's "up next" heading.
fn up_next_count(ctx: &Ctx) -> Computed<String> {
    ctx.player
        .queue_state()
        .map(|(items, current)| crate::queue_edit::up_next(items.len(), current).to_string())
}

/// The legacy activity rail: collapsed to a 48px strip with a chevron; opened it shows the up-next queue.
fn side_panel(ctx: &Ctx, open: Value<bool>, clearing: Value<bool>) -> DomNode {
    let toggle = bind!(open, |_| {
        let now_open = vertigo::transaction(|c| !open.get(c));
        open.set(now_open);
        // Focus follows the panel (upstream): the hidden handle and the inert content never keep it.
        focus_without_scroll(if now_open {
            "activity-panel-collapse"
        } else {
            "activity-panel-handle"
        });
    });
    // Upstream `UnifiedPanel`: the frame and the box share one width, the box grows from the frame's right edge
    // and clips its content, so the collapsed queue never hangs past the screen as scrollable overflow (scrolling
    // it into view would slide the page and leave the rows under the strip).
    let width_style = open.map(|o| format!("width: {}px;", if o { 380 } else { 48 }));
    let handle_class = open.map(|o| {
        let base = "absolute left-0 top-0 bottom-0 w-12 flex items-center justify-center cursor-pointer hover:bg-[var(--bg-tertiary)] transition-colors duration-200 z-(--z-raised)";
        if o {
            format!("{base} pointer-events-none opacity-0")
        } else {
            base.to_owned()
        }
    });
    let handle_tabindex = open.map(|o| o.then(|| "-1".to_owned()));
    let handle_hidden = flag(open.to_computed());
    let body_class = open.map(|o| {
        if o {
            "absolute inset-y-0 left-0 flex flex-col transition-opacity duration-300 opacity-100"
        } else {
            "absolute inset-y-0 left-0 flex flex-col transition-opacity duration-300 opacity-0 pointer-events-none"
        }
        .to_owned()
    });
    let expanded = open.map(|o| o.to_string());
    let hidden = flag(open.map(|o| !o));
    dom! {
        <div class="shrink-0 h-full relative z-(--z-raised) transition-[width] duration-300 ease-[cubic-bezier(0.25,1,0.5,1)] motion-reduce:transition-none tablet:hidden" style={width_style.clone()}>
            <div id="activity-panel" class="absolute inset-y-0 right-0 bg-[var(--bg-primary)] overflow-hidden transition-[width] duration-300 ease-[cubic-bezier(0.25,1,0.5,1)] motion-reduce:transition-none rounded-lg" style={width_style}>
                <button type="button" id="activity-panel-handle" class={handle_class} tabindex={handle_tabindex} aria-hidden={handle_hidden}
                    title={ctx.prefs.text(Msg::OpenPanel)} aria-label={ctx.prefs.text(Msg::ToggleQueuePanel)} aria-expanded={expanded} aria-controls="activity-panel-body" on_click={toggle.clone()}>
                    {icon("chevron-left", "w-5 h-5 text-[var(--text-muted)]")}
                </button>
                <div id="activity-panel-body" class={body_class} style="width: 380px;" inert={hidden}>
                    <div class="flex items-center justify-between px-4 py-3 border-b border-white/5">
                        <div class="flex items-center gap-2">
                            <div class="w-1.5 h-1.5 bg-brand rounded-full"></div>
                            <span class="t-eyebrow">{ctx.prefs.text(Msg::QueueEyebrow)}</span>
                            <span class="t-meta tabular-nums" data-testid="queue-up-next-count">{up_next_count(ctx)}</span>
                        </div>
                        <button type="button" id="activity-panel-collapse" class="p-1 hover:bg-white/10 transition-colors duration-200" title={ctx.prefs.text(Msg::CollapsePanel)} aria-label={ctx.prefs.text(Msg::CollapsePanel)} on_click={toggle}>
                            {icon("chevron-right", "w-4 h-4 text-[var(--text-muted)]")}
                        </button>
                    </div>
                    {crate::queue_panel::queue_view(ctx, "desk", clearing)}
                </div>
            </div>
        </div>
    }
}

/// Focuses `#id` once the change is drawn, without scrolling the clipped page row sideways to reveal it.
fn focus_without_scroll(id: &'static str) {
    if !get_driver().is_browser() {
        return;
    }
    get_driver().spawn(async move {
        get_driver().next_paint().await;
        get_driver()
            .dom_access()
            .root("window")
            .call(
                "eval",
                vec![vertigo::JsJson::String(format!(
                    "document.getElementById(\"{id}\")?.focus({{preventScroll: true}})"
                ))],
            )
            .exec();
    });
}

/// The phone / tablet queue: a bottom sheet opened from the mini player.
fn queue_sheet(ctx: &Ctx, open: Value<bool>, clearing: Value<bool>) -> DomNode {
    let view = bind!(ctx, open, clearing, |shown: bool| {
        if !shown {
            return dom! { <span class="hidden" /> };
        }
        let close = bind!(open, |_| {
            open.set(false);
        });
        let on_key = bind!(open, |event: vertigo::KeyDownEvent| {
            if event.key == "Escape" {
                open.set(false);
                return true;
            }
            false
        });
        if get_driver().is_browser() {
            get_driver().spawn(async {
                get_driver().next_paint().await;
                get_driver()
                    .dom_access()
                    .root("window")
                    .call(
                        "eval",
                        vec![vertigo::JsJson::String(
                            "document.getElementById(\"queue-sheet-close\")?.focus()".to_owned(),
                        )],
                    )
                    .exec();
            });
        }
        dom! {
            <div class="fixed inset-0 z-(--z-panel) min-[1025px]:hidden" on_key_down={on_key}>
                <div class="absolute inset-0 bg-black/70" on_click={close.clone()}></div>
                <div id="queue-sheet" role="dialog" aria-modal="true" aria-label={ctx.prefs.text(Msg::QueueEyebrow)}
                    class="absolute inset-x-0 bottom-0 top-[15vh] rounded-t-2xl bg-[var(--bg-primary)] border-t border-white/10 flex flex-col overflow-hidden animate-panel-up"
                    style="padding-bottom: env(safe-area-inset-bottom);">
                    <div class="flex items-center justify-between px-4 py-3 border-b border-white/5">
                        <div class="flex items-center gap-2">
                            <div class="w-1.5 h-1.5 bg-brand rounded-full"></div>
                            <span class="t-eyebrow">{ctx.prefs.text(Msg::QueueEyebrow)}</span>
                            <span class="t-meta tabular-nums">{up_next_count(&ctx)}</span>
                        </div>
                        <button type="button" id="queue-sheet-close" data-testid="queue-sheet-close" class="w-10 h-10 flex items-center justify-center rounded-full hover:bg-white/10 transition-colors"
                            aria-label={ctx.prefs.text(Msg::CloseQueue)} title={ctx.prefs.text(Msg::CloseQueue)} on_click={close}>
                            {icon("x", "w-5 h-5 text-[var(--text-muted)]")}
                        </button>
                    </div>
                    {crate::queue_panel::queue_view(&ctx, "phone", clearing.clone())}
                </div>
            </div>
        }
    });
    open.to_computed().render_value(view)
}

/// The mini player's queue button (opens [`queue_sheet`]).
fn queue_button(ctx: &Ctx, open: Value<bool>) -> Rc<dyn Fn() -> DomNode> {
    let ctx = ctx.clone();
    Rc::new(move || {
        let show = bind!(open, |_| open.set(true));
        let expanded = open.map(|o| o.to_string());
        dom! {
            <button type="button" data-testid="queue-open" aria-haspopup="dialog" aria-expanded={expanded}
                class="w-10 h-10 rounded-full flex items-center justify-center text-[var(--text-secondary)] hover:text-white hover:bg-white/10 transition"
                aria-label={ctx.prefs.text(Msg::ShowQueue)} title={ctx.prefs.text(Msg::ShowQueue)} on_click={show}>
                {icon("list-music", "w-5 h-5")}
            </button>
        }
    })
}

// ---- phone / tablet: bottom navigation and drawer ---------------------------------------------------------

fn bottom_nav_item(
    href: String,
    label: Computed<String>,
    name: &'static str,
    active: Computed<bool>,
) -> DomNode {
    let class = active.map(|a| {
        if a {
            "flex flex-col items-center justify-center flex-1 h-full py-2 transition-colors duration-200 landscape-short:flex-row landscape-short:gap-2 landscape-short:py-0 text-white"
        } else {
            "flex flex-col items-center justify-center flex-1 h-full py-2 transition-colors duration-200 landscape-short:flex-row landscape-short:gap-2 landscape-short:py-0 text-[var(--text-muted)] active:text-gray-300"
        }
        .to_owned()
    });
    let label_class = active.map(|a| {
        if a {
            "text-micro tracking-wide transition-colors duration-200 font-semibold"
        } else {
            "text-micro tracking-wide transition-colors duration-200 font-medium"
        }
        .to_owned()
    });
    let glyph = active.render_value(move |a| {
        if a {
            icon(
                name,
                "w-5 h-5 mb-1 transition-all duration-200 landscape-short:mb-0 text-white",
            )
        } else {
            icon(
                name,
                "w-5 h-5 mb-1 transition-all duration-200 landscape-short:mb-0",
            )
        }
    });
    dom! {
        <a class={class} aria-label={label.clone()} href={href}>
            {glyph}
            <span class={label_class}>{label}</span>
        </a>
    }
}

fn bottom_nav(prefs: &crate::prefs::Prefs, route: Computed<Route>) -> DomNode {
    let collection = bottom_nav_item(
        Route::Artists.to_string(),
        prefs.text(Msg::NavCollection),
        "library",
        route.map(|r| is_collection(&r)),
    );
    let vibe = bottom_nav_item(
        Route::Vibe { track: None }.to_string(),
        prefs.text(Msg::NavVibe),
        "orbit",
        route.map(|r| is_vibe(&r)),
    );
    let search = bottom_nav_item(
        Route::Search.to_string(),
        prefs.text(Msg::NavSearch),
        "search",
        route.map(|r| r == Route::Search),
    );
    let playlists = bottom_nav_item(
        Route::Playlists.to_string(),
        prefs.text(Msg::NavPlaylists),
        "list-music",
        route.map(|r| is_playlists(&r)),
    );
    let podcasts = bottom_nav_item(
        Route::Podcasts.to_string(),
        prefs.text(Msg::NavPodcasts),
        "mic-vocal",
        route.map(|r| is_podcasts(&r)),
    );
    dom! {
        <nav class="fixed bottom-0 left-0 right-0 z-(--z-nav) bg-black border-t border-white/10 min-[1025px]:hidden" role="navigation" aria-label={prefs.text(Msg::MainNavigation)}>
            <div class="flex items-center justify-around" style="height: var(--nav-h);">
                {collection}
                {vibe}
                {search}
                {playlists}
                {podcasts}
            </div>
        </nav>
    }
}

/// The version beside the logo (upstream `TopBar` version chip): unread news opens the window, otherwise
/// `/changelog`.
fn version_chip(prefs: &Prefs, wn: &WhatsNew, open: Rc<dyn Fn()>) -> DomNode {
    whats_new::chip(prefs, wn, open)
}

/// The phone menu's "What's new in vX" row above Sign out (upstream `MobileSidebar`): closes the menu first.
fn whats_new_entry(
    prefs: &Prefs,
    wn: &WhatsNew,
    close_menu: Value<bool>,
    open: Rc<dyn Fn()>,
) -> DomNode {
    whats_new::menu_entry(
        prefs,
        wn,
        Rc::new(move || {
            close_menu.set(false);
            open();
        }),
    )
}

fn drawer(ctx: &Ctx, wn: &WhatsNew, open_whats_new: Rc<dyn Fn()>) -> DomNode {
    let scanning = Value::new(false);
    let admin = admin_session(ctx);
    ctx.menu_open
        .to_computed()
        .render_value(bind!(ctx, scanning, admin, wn, open_whats_new, |open: bool| {
            if !open {
                return dom! { <span /> };
            }
            let close = bind!(ctx, |_| ctx.menu_open.set(false));
            let scan = bind!(ctx, scanning, |_| {
                ctx.menu_open.set(false);
                start_scan(&ctx, scanning.clone());
            });
            let sign_out = bind!(ctx, |_| {
                ctx.menu_open.set(false);
                ctx.sign_out();
            });
            // Upstream's phone menu adds its quick links (discover, radio, releases, stats) to the tab bar's
            // destinations; aether-web has radio of those so far.
            let on_radio = is_radio(&vertigo::transaction(|c| ctx.router.get(c)));
            let radio_class = if on_radio {
                "flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 bg-white/10 text-white"
            } else {
                "flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 text-[var(--text-secondary)] hover:text-white hover:bg-white/5"
            };
            let radio_current = Value::new(on_radio.then(|| "page".to_owned())).to_computed();
            let soulseek_link = admin.render_value(bind!(ctx, close, |admin: bool| {
                if !admin {
                    return dom! { <span class="hidden" /> };
                }
                dom! {
                    <a class="flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 text-[var(--text-secondary)] hover:text-white hover:bg-white/5"
                        href={Route::Soulseek.to_string()} on_click={close.clone()}>
                        {icon("download", "w-5 h-5")}
                        <span class="text-sm font-medium">{ctx.prefs.text(Msg::NavSoulseek)}</span>
                    </a>
                }
            }));
            dom! {
                <div class="min-[1025px]:hidden">
                    <div class="fixed inset-0 bg-black/60 z-(--z-drawer-backdrop) transition-opacity duration-200" on_click={close.clone()}></div>
                    <div class="fixed inset-y-0 left-0 w-[280px] bg-[var(--bg-primary)] z-(--z-drawer) flex flex-col overflow-hidden border-r border-white/[0.06]">
                        <div class="flex items-center justify-between px-5 py-4 border-b border-white/[0.06]">
                            <a class="flex items-center gap-3" href={Route::Home.to_string()} on_click={close.clone()}>
                                {aether_mark(32, "aether-mark inline-block shrink-0")}
                                <span class="text-lg font-bold text-white tracking-tight">{PRODUCT_NAME}</span>
                            </a>
                            <button class="w-9 h-9 flex items-center justify-center text-[var(--text-muted)] hover:text-white transition-colors duration-200 rounded-full hover:bg-white/10"
                                aria-label={ctx.prefs.text(Msg::CloseMenu)} on_click={close.clone()}>
                                {icon("x", "w-5 h-5")}
                            </button>
                        </div>
                        <nav class="flex-1 overflow-y-auto py-4" role="navigation" aria-label={ctx.prefs.text(Msg::MobileMenu)}>
                            <div class="px-3 mb-6">
                                <div class="text-xs font-semibold text-[var(--text-muted)] px-3 mb-2">{ctx.prefs.text(Msg::QuickLinks)}</div>
                                <a class={radio_class} href={Route::Radio.to_string()} aria-current={radio_current} on_click={close.clone()}>
                                    {icon("radio", "w-5 h-5")}
                                    <span class="text-sm font-medium">{ctx.prefs.text(Msg::NavRadio)}</span>
                                </a>
                                {soulseek_link}
                                <a class="flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 text-[var(--text-secondary)] hover:text-white hover:bg-white/5"
                                    href={Route::Stats.to_string()} on_click={close.clone()}>
                                    <span class="text-sm font-medium">{ctx.prefs.text(Msg::NavStats)}</span>
                                </a>
                            </div>
                            <div class="px-3">
                                <div class="text-xs font-semibold text-[var(--text-muted)] px-3 mb-2">{ctx.prefs.text(Msg::DrawerActions)}</div>
                                <button class="w-full flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 text-left text-[var(--text-secondary)] hover:text-white hover:bg-white/5 disabled:opacity-50" on_click={scan} disabled={flag(admin.map(|allowed| !allowed))}>
                                    {icon("refresh-cw", "w-5 h-5")}
                                    <span class="text-sm font-medium">{ctx.prefs.text(Msg::SyncLibraryAction)}</span>
                                </button>
                                <a class="flex items-center gap-3 px-3 py-3 rounded-lg transition-colors duration-200 text-[var(--text-secondary)] hover:text-white hover:bg-white/5" href={Route::Settings.to_string()} on_click={close}>
                                    {icon("settings", "w-5 h-5")}
                                    <span class="text-sm font-medium">{ctx.prefs.text(Msg::SettingsTitle)}</span>
                                </a>
                            </div>
                        </nav>
                        <div class="border-t border-white/[0.06] p-3">
                            {whats_new_entry(&ctx.prefs, &wn, ctx.menu_open.clone(), open_whats_new.clone())}
                            <button class="w-full flex items-center gap-3 px-3 py-3 rounded-lg text-danger-light hover:brightness-125 hover:bg-danger/10 transition-colors duration-200" on_click={sign_out}>
                                {icon("power", "w-5 h-5")}
                                <span class="text-sm font-medium">{ctx.prefs.text(Msg::Logout)}</span>
                            </button>
                        </div>
                    </div>
                </div>
            }
        }))
}

#[cfg(test)]
mod nav_tests {
    use super::{home_link_class, is_collection};
    use crate::route::Route;

    const ID: &str = "00000000-0000-0000-0000-000000000001";

    /// Upstream `NAV.home.match` is `["/"]` and `isCurrentNav` never treats `/` as a prefix.
    #[test]
    fn the_home_button_is_lit_only_on_home() {
        for compact in [false, true] {
            assert!(home_link_class(&Route::Home, compact).contains("bg-white text-black"));
            for other in [
                Route::Artists,
                Route::Album { id: ID.into() },
                Route::Mix { id: "m".into() },
                Route::Search,
                Route::Changelog,
            ] {
                let class = home_link_class(&other, compact);
                assert!(!class.contains("bg-white"), "{other} {class}");
                assert!(class.contains("bg-[var(--bg-primary)]"), "{other} {class}");
            }
        }
    }

    /// Upstream `NAV.collection.match`: `/collection`, `/library`, `/album`, `/artist`, `/mix` and pages beneath
    /// them, never `/`.
    #[test]
    fn collection_is_lit_on_its_pages_and_not_on_home() {
        assert!(!is_collection(&Route::Home));
        for route in [
            Route::Artists,
            Route::Albums { artist: None },
            Route::Tracks { album: None },
            Route::Album { id: ID.into() },
            Route::Artist { id: ID.into() },
            Route::Mix { id: "m".into() },
        ] {
            assert!(is_collection(&route), "{route}");
        }
        for route in [
            Route::Search,
            Route::Radio,
            Route::Changelog,
            Route::Playlists,
        ] {
            assert!(!is_collection(&route), "{route}");
        }
    }
}

#[cfg(test)]
mod whats_new_tests {
    use std::rc::Rc;

    use vertigo::dev::inspect::{DomDebugFragment, log_start};

    use crate::auth::MemoryStorage;
    use crate::i18n::Locale;
    use crate::prefs::Prefs;
    use crate::whats_new::WhatsNew;

    fn link(f: &DomDebugFragment) -> Vec<(String, Option<String>)> {
        f.map
            .values()
            .filter(|n| n.name.as_str() == "a")
            .map(|n| {
                (
                    n.attrs.get(&"href".into()).cloned().unwrap_or_default(),
                    n.attrs.get(&"aria-label".into()).cloned(),
                )
            })
            .collect()
    }

    fn texts(f: &DomDebugFragment) -> Vec<String> {
        f.map.values().filter_map(|n| n.text.clone()).collect()
    }

    fn buttons(f: &DomDebugFragment, testid: &str) -> usize {
        f.map
            .values()
            .filter(|n| {
                n.name.as_str() == "button"
                    && n.attrs
                        .get(&"data-testid".into())
                        .is_some_and(|v| v == testid)
            })
            .count()
    }

    /// Upstream's chip is a button: unread news opens the window, otherwise it goes to /changelog.
    #[test]
    fn the_version_chip_asks_whats_new_instead_of_linking() {
        let prefs = Prefs::new(Rc::new(MemoryStorage::default()), None);
        log_start();
        let node = super::version_chip(&prefs, &WhatsNew::default(), Rc::new(|| {}));
        let f = DomDebugFragment::from_log();
        drop(node);
        let version = env!("CARGO_PKG_VERSION");
        assert!(link(&f).is_empty(), "{:?}", link(&f));
        assert_eq!(buttons(&f, "version-chip"), 1);
        assert!(texts(&f).contains(&format!("v{version}")));
    }

    #[test]
    fn the_phone_menu_entry_asks_whats_new_instead_of_linking() {
        let prefs = Prefs::new(Rc::new(MemoryStorage::default()), None);
        prefs.set_locale(Locale::Pl);
        log_start();
        let node = super::whats_new_entry(
            &prefs,
            &WhatsNew::default(),
            vertigo::Value::new(true),
            Rc::new(|| {}),
        );
        let f = DomDebugFragment::from_log();
        drop(node);
        let version = env!("CARGO_PKG_VERSION");
        assert!(link(&f).is_empty(), "{:?}", link(&f));
        assert_eq!(buttons(&f, "drawer-whats-new"), 1);
        assert!(
            texts(&f).contains(&format!("Co nowego w v{version}")),
            "{:?}",
            texts(&f)
        );
    }
}

#[cfg(test)]
mod profile_tests {
    #[test]
    fn header_lists_only_siblings_for_switching() {
        let data: aether_api_types::profiles::ProfilesResponse = serde_json::from_value(serde_json::json!({
            "profiles": [
                {"id":"00000000-0000-0000-0000-000000000001","name":"Main","kind":"main","isMain":true,"avatar":null,"createdAt":"now"},
                {"id":"00000000-0000-0000-0000-000000000002","name":"Kids","kind":"kids","isMain":false,"avatar":"cat","createdAt":"now"}
            ], "current":"00000000-0000-0000-0000-000000000002", "max":5
        })).unwrap();
        let siblings = super::siblings(&data);
        assert_eq!(siblings.len(), 1);
        assert_eq!(siblings[0].name, "Main");
    }
}

#[cfg(test)]
mod side_panel_tests {
    use std::rc::Rc;

    use vertigo::dev::inspect::{DomDebugFragment, DomDebugNode, log_start};
    use vertigo::{DomElement, Value};

    use crate::api::client::ApiClient;
    use crate::auth::{MemoryStorage, Session};
    use crate::player::Player;
    use crate::prefs::Prefs;
    use crate::ui::{Ctx, Refine};

    fn ctx() -> Ctx {
        let session = Session::new(Rc::new(MemoryStorage::default()));
        let client = ApiClient::new(session.token(), || {});
        let player = Player::new(client.clone(), session.clone());
        Ctx {
            client,
            session,
            router: vertigo::router::Router::new_history_router(),
            player,
            refresh: Value::new(0),
            playlists_rev: Value::new(0),
            profiles_rev: Value::new(0),
            query: Value::new(String::new()),
            refine: Value::new(Refine::default()),
            refine_open: Value::new(false),
            menu_open: Value::new(false),
            toast: Value::new(None),
            vibe: Default::default(),
            home: Default::default(),
            moods: Default::default(),
            alerts: Default::default(),
            prefs: Prefs::new(Rc::new(MemoryStorage::default()), None),
        }
    }

    fn draw(open: bool) -> DomDebugFragment {
        let ctx = ctx();
        log_start();
        let node = DomElement::new("div").child(super::side_panel(
            &ctx,
            Value::new(open),
            Value::new(false),
        ));
        let f = DomDebugFragment::from_log();
        drop(node);
        f
    }

    fn by_id<'a>(f: &'a DomDebugFragment, id: &str) -> &'a DomDebugNode {
        f.map
            .values()
            .find(|n| n.attrs.get(&"id".into()).is_some_and(|v| v == id))
            .unwrap_or_else(|| panic!("no #{id}"))
    }

    fn attr(n: &DomDebugNode, name: &'static str) -> String {
        n.attrs.get(&name.into()).cloned().unwrap_or_default()
    }

    /// Upstream `UnifiedPanel`: the collapsed box is only as wide as its handle and clips what it holds, so the
    /// hidden queue never hangs past the screen (where scrolling it into view slides the page and covers the
    /// rows with the strip).
    #[test]
    fn the_collapsed_panel_clips_its_content_to_the_strip() {
        let f = draw(false);
        let panel = by_id(&f, "activity-panel");
        assert!(attr(panel, "class").contains("overflow-hidden"));
        let style = attr(panel, "style");
        assert!(style.contains("width: 48px"), "{style}");
        assert!(!style.contains("translateX"), "{style}");
        let body = by_id(&f, "activity-panel-body");
        assert!(attr(body, "style").contains("width: 380px"));
        assert_eq!(attr(body, "inert"), "true");
    }

    /// Open, the handle steps aside (upstream hides it) so it never covers the queue rows' left edge.
    #[test]
    fn the_open_panel_handle_does_not_cover_the_rows() {
        let f = draw(true);
        let panel = by_id(&f, "activity-panel");
        assert!(attr(panel, "style").contains("width: 380px"));
        let handle = by_id(&f, "activity-panel-handle");
        assert!(attr(handle, "class").contains("pointer-events-none"));
        assert_eq!(attr(handle, "tabindex"), "-1");
        assert_eq!(attr(handle, "aria-hidden"), "true");
        assert!(attr(by_id(&f, "activity-panel-body"), "inert").is_empty());
    }
}
