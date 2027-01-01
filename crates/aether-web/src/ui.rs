//! Shared presentation: the app context, the class vocabulary every view builds on (buttons, inputs,
//! cards, track rows, page headers: the same Tailwind classes as the legacy components), the
//! `Resource` (loading / error / ready) view and the pager.

use std::rc::Rc;

use vertigo::router::Router;
use vertigo::{Computed, DomNode, EmbedDom, Resource, Value, dom, dom_element, get_driver};

use crate::api::client::ApiClient;
use crate::auth::Session;
use crate::i18n::{Msg, page_of, page_range};
use crate::icons::icon;
use crate::player::Player;
use crate::prefs::Prefs;
use crate::route::Route;

/// Items per page the collection offers in the Refine panel (legacy `PER_PAGE_OPTIONS`).
pub const PER_PAGE_OPTIONS: [i64; 4] = [24, 40, 80, 200];

/// The collection's Refine choices: sort order (`sortBy` of the library endpoints) and items per page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Refine {
    pub sort: &'static str,
    pub per_page: i64,
}

impl Default for Refine {
    /// What the collection shows when nothing was refined (the legacy default: name A-Z, 40 per page).
    fn default() -> Self {
        Refine {
            sort: "name",
            per_page: 40,
        }
    }
}

/// What every page needs. Cheap to clone (all handles).
#[derive(Clone)]
pub struct Ctx {
    pub client: ApiClient,
    pub session: Session,
    pub router: Router<Route>,
    pub player: Player,
    /// Bumped when the library changed (a scan finished) so the visible list refetches.
    pub refresh: Value<u32>,
    /// Bumped when a playlist was created, renamed, deleted or changed so the sidebar refetches.
    pub playlists_rev: Value<u32>,
    /// Bumped after profile CRUD so both persistent header switchers refetch.
    pub profiles_rev: Value<u32>,
    /// The page's own breadcrumb steps (D-406).
    pub crumbs: crate::breadcrumbs::Tail,
    /// The search box of the top bar; the search page shows the results for it.
    pub query: Value<String>,
    /// Sort and page size of the collection tabs, and whether the Refine panel is open.
    pub refine: Value<Refine>,
    pub refine_open: Value<bool>,
    /// The phone / tablet "More" sheet.
    pub menu_open: Value<bool>,
    /// A transient message `(id, text)` shown by the shell for a few seconds.
    pub toast: Value<Option<(u32, String)>>,
    /// The vibe page's map and map loader, kept across visits.
    pub vibe: crate::pages::vibe::Shared,
    /// Home's sections as they last answered, kept across visits (upstream's query cache).
    pub home: crate::pages::home_cache::Shared,
    /// The library's mood summary for the collection band and card dots, kept across visits.
    pub moods: crate::library_moods::Shared,
    /// The notification bell's count, list and panel (D-393), shared by both top bars.
    pub alerts: crate::alerts::Shared,
    /// `GET /api/auth/me`, asked once per document for the admin checks ([`Ctx::me`]).
    pub me: SharedMe,
    /// Interface language and theme (device-level in this slice).
    pub prefs: crate::prefs::Prefs,
    /// The heart buttons' favourites playlist.
    pub favorites: crate::favorites::Shared,
}

/// The signed-in account as `/api/auth/me` answered it, shared by every admin check of the page.
/// A person or profile change replaces the document, so one answer holds for its life.
#[derive(Clone)]
pub struct SharedMe {
    state: Value<Resource<Rc<aether_api_types::auth::MeResponse>>>,
    asked: Rc<std::cell::Cell<bool>>,
}

impl Default for SharedMe {
    fn default() -> Self {
        Self {
            state: Value::new(Resource::Loading),
            asked: Rc::new(std::cell::Cell::new(false)),
        }
    }
}

impl Ctx {
    /// The signed-in account, asked for once per document (again after a failed answer).
    pub fn me(&self) -> Computed<Resource<Rc<aether_api_types::auth::MeResponse>>> {
        let shared = self.me.clone();
        if !shared.asked.replace(true) {
            let client = self.client.clone();
            let task = shared.clone();
            get_driver().spawn(async move {
                let state = match client
                    .get::<aether_api_types::auth::MeResponse>("/api/auth/me")
                    .await
                {
                    Ok(me) => Resource::Ready(Rc::new(me)),
                    Err(e) => {
                        task.asked.set(false);
                        Resource::Error(e.message)
                    }
                };
                task.state.set(state);
            });
        }
        shared.state.to_computed()
    }

    /// Whether the account may use admin controls ([`crate::auth::is_admin`]); false until known.
    pub fn is_admin(&self) -> Computed<bool> {
        self.me()
            .map(|state| matches!(state, Resource::Ready(me) if crate::auth::is_admin(&me)))
    }
    /// Signs out: the server ends the session and drops the refresh cookie first (audit A-2), then
    /// this page forgets the token. A failed call (offline) still signs the page out.
    pub fn sign_out(&self) {
        self.end_session("/api/auth/logout");
    }

    /// Signs every device of the account out, this one included.
    pub fn sign_out_everywhere(&self) {
        self.end_session("/api/auth/logout-all");
    }

    fn end_session(&self, path: &'static str) {
        let ctx = self.clone();
        get_driver().spawn(async move {
            let _ = ctx
                .client
                .post::<_, serde_json::Value>(path, &serde_json::json!({}))
                .await;
            ctx.client.retire();
            ctx.player.stop();
            ctx.session.sign_out();
            get_driver().history_replace("/login");
            crate::app::forget_covers_then_open("/login");
        });
    }

    /// Shows `message` in the toast for four seconds (a newer message replaces it and restarts the clock).
    pub fn notify(&self, message: impl Into<String>) {
        let id =
            vertigo::transaction(|c| self.toast.get(c)).map_or(1, |(id, _)| id.wrapping_add(1));
        self.toast.set(Some((id, message.into())));
        let toast = self.toast.clone();
        get_driver().spawn(async move {
            get_driver().sleep(4000).await;
            if vertigo::transaction(|c| toast.get(c)).is_some_and(|(current, _)| current == id) {
                toast.set(None);
            }
        });
    }
}

// ---- the class vocabulary (ported from frontend/components/ui and the page components) ------------------------

/// `Button` primary, size md.
pub const BTN_PRIMARY: &str = "inline-flex items-center justify-center gap-2 rounded-lg font-semibold transition-colors duration-200 disabled:opacity-50 disabled:cursor-not-allowed bg-brand hover:bg-brand-hover text-black min-h-12 px-6 text-sm";
/// Text input of the forms.
pub const INPUT: &str = "w-full px-4 py-2.5 bg-white/5 border border-white/10 rounded-lg text-white placeholder:text-[var(--text-muted)] focus:outline-none focus:ring-2 focus:ring-brand/30 focus:border-transparent transition-all duration-200";
pub const LABEL: &str = "block text-sm font-medium text-[var(--text-primary)] mb-1.5";

/// An empty state: big icon, heading, one line of help (plain text or a language-following `Computed`).
/// Calls `window.aether.<method>(args…)` from `bridge.js` (served as `/aether.js`): values go
/// in as arguments, never as code, so the page needs no `eval` (CSP without 'unsafe-eval').
/// `Null` in SSR and tests.
pub fn bridge(method: &str, args: Vec<vertigo::JsJson>) -> vertigo::JsJson {
    if !get_driver().is_browser() {
        return vertigo::JsJson::Null;
    }
    get_driver()
        .dom_access()
        .root("window")
        .get("aether")
        .call(method, args)
        .fetch()
}

/// [`bridge`] once the next change is drawn, e.g. to move focus.
pub fn bridge_after_paint(method: &'static str, args: Vec<vertigo::JsJson>) {
    if !get_driver().is_browser() {
        return;
    }
    get_driver().spawn(async move {
        get_driver().next_paint().await;
        bridge(method, args);
    });
}

/// A string argument for [`bridge`].
pub fn js(text: impl Into<String>) -> vertigo::JsJson {
    vertigo::JsJson::String(text.into())
}

pub fn empty_state(
    icon_name: &'static str,
    heading: impl EmbedDom,
    text: impl EmbedDom,
) -> DomNode {
    dom! {
        <div class="flex flex-col items-center justify-center py-12 md:py-16 text-center px-4">
            <div class="mb-4 text-[var(--text-muted)]">{icon(icon_name, "w-16 h-16")}</div>
            <h3 class="text-lg md:text-xl font-medium text-white mb-2">{heading}</h3>
            <p class="text-sm md:text-base text-[var(--text-muted)] mb-6 max-w-md">{text}</p>
        </div>
    }
}

/// The loading row; its text follows the language in place.
pub fn loading_row(prefs: &Prefs) -> DomNode {
    dom! { <p class="py-8 text-sm text-[var(--text-muted)]">{prefs.text(Msg::Loading)}</p> }
}

/// The error row: the API's message as received (never translated).
pub fn error_row(message: String) -> DomNode {
    dom! { <p class="py-8 text-sm text-danger-light">{message}</p> }
}

/// The one loading / error / ready presentation every data-driven view goes through.
pub fn resource_view<T: PartialEq + 'static>(
    prefs: &Prefs,
    resource: Computed<Resource<Rc<T>>>,
    render: impl Fn(Rc<T>) -> DomNode + 'static,
) -> DomNode {
    let prefs = prefs.clone();
    resource.render_value(move |state| match state {
        Resource::Loading => loading_row(&prefs),
        Resource::Error(message) => error_row(message),
        Resource::Ready(data) => render(data),
    })
}

/// Text that never changes (library metadata) where a language-following `Computed` is expected.
pub fn fixed_text(text: impl Into<String>) -> Computed<String> {
    Value::new(text.into()).to_computed()
}

/// A boolean HTML attribute: present (`disabled="true"`) when `on`, removed otherwise. (vertigo writes
/// `Computed<bool>` as the string "false", which HTML still treats as present.)
pub fn flag(on: Computed<bool>) -> Computed<Option<String>> {
    on.map(|b| b.then(|| "true".to_owned()))
}

/// [`flag`] for a value known at render time.
pub fn flag_now(on: bool) -> Computed<Option<String>> {
    flag(Value::new(on).to_computed())
}

/// A list of rows as one node.
pub fn rows_box(rows: Vec<DomNode>) -> DomNode {
    dom_element! { <div /> }.children(rows).into()
}

/// Number of pages for `total` items.
pub fn total_pages(total: i64, per_page: i64) -> i64 {
    ((total + per_page - 1) / per_page).max(1)
}

pub fn has_next(offset: i64, shown: usize, total: i64) -> bool {
    offset + (shown as i64) < total
}

const PAGER_BUTTON: &str = "flex items-center justify-center min-h-[44px] min-w-[44px] rounded-lg border border-white/10 bg-white/5 text-[var(--text-secondary)] transition-colors hover:text-white hover:bg-white/10 hover:border-white/20 disabled:opacity-30 disabled:cursor-not-allowed disabled:hover:text-gray-400 disabled:hover:bg-white/5 disabled:hover:border-white/10 focus-visible:outline focus-visible:outline-2 focus-visible:outline-[var(--color-brand)]";

/// Previous / next controls under a list (the legacy `Pagination`; nothing when there is one page).
/// `offset` is the page the list is showing.
pub fn pager(
    prefs: &Prefs,
    offset: Value<i64>,
    current: i64,
    shown: usize,
    total: i64,
    per_page: i64,
) -> DomNode {
    let pages = total_pages(total, per_page);
    if pages <= 1 {
        return dom! { <span /> };
    }
    let page = current / per_page + 1;
    let go = |target: i64| {
        let offset = offset.clone();
        move |_| offset.set((target - 1).max(0) * per_page)
    };
    let (first, prev, next, last) = (go(1), go(page - 1), go(page + 1), go(pages));
    let at_first = current <= 0;
    let at_last = !has_next(current, shown, total);
    // One sentence per language (word order is the language's), so the numbers are no longer separate spans.
    let position = prefs.format(move |l| page_of(l, page, pages));
    let label = prefs.format(move |l| format!(" ({})", page_range(l, current, shown, total)));
    dom! {
        <nav aria-label={prefs.text(Msg::Pagination)} class="flex items-center justify-center gap-2 pt-6 mt-12 border-t border-white/5">
            <button class={PAGER_BUTTON} aria-label={prefs.text(Msg::FirstPage)} on_click={first} disabled={flag_now(at_first)}>
                {icon("chevron-left", "w-4 h-4")}
            </button>
            <button class={PAGER_BUTTON} aria-label={prefs.text(Msg::PreviousPage)} on_click={prev} disabled={flag_now(at_first)}>
                {icon("chevron-left", "w-4 h-4")}
            </button>
            <p class="px-3 text-sm text-[var(--text-secondary)] tabular-nums whitespace-nowrap">
                <span class="text-white font-medium">{position}</span>
                <span class="sr-only">{label}</span>
            </p>
            <button class={PAGER_BUTTON} aria-label={prefs.text(Msg::NextPage)} on_click={next} disabled={flag_now(at_last)}>
                {icon("chevron-right", "w-4 h-4")}
            </button>
            <button class={PAGER_BUTTON} aria-label={prefs.text(Msg::LastPage)} on_click={last} disabled={flag_now(at_last)}>
                {icon("chevron-right", "w-4 h-4")}
            </button>
        </nav>
    }
}

/// `/api/library/cover-art/<id>?size=<n>&token=<token>`: `<img>` cannot send headers, so a stream
/// token travels in the query (the server refuses an access token there, D-389). `None` when there is no art id or no session.
pub fn cover_url(art_id: &str, size: u32, token: Option<&str>) -> Option<String> {
    if art_id.is_empty() {
        return None;
    }
    let token = token?;
    Some(format!(
        "/api/library/cover-art/{art_id}?size={size}&token={token}"
    ))
}

/// Upstream `CachedImage`'s resized covers: a library cover asked for at a size is also offered at 2x and 3x
/// (the server resizes up to 2048 px), so a high-density screen gets a sharp one. Anything else gets no
/// `srcset` (empty, which browsers ignore).
pub fn cover_srcset(src: &str) -> String {
    const MAX: u32 = 2048;
    if !src.starts_with("/api/library/cover-art/") {
        return String::new();
    }
    let Some((head, tail)) = src.split_once("size=") else {
        return String::new();
    };
    if !(head.ends_with('?') || head.ends_with('&')) {
        return String::new();
    }
    let digits = tail
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(tail.len());
    let Ok(size) = tail[..digits].parse::<u32>() else {
        return String::new();
    };
    let rest = &tail[digits..];
    let at = |n: u32| format!("{head}size={}{rest}", (size * n).min(MAX));
    format!("{} 1x, {} 2x, {} 3x", at(1), at(2), at(3))
}

/// `m:ss` for a duration in seconds.
pub fn format_time(secs: f64) -> String {
    let total = if secs.is_finite() && secs > 0.0 {
        secs as u64
    } else {
        0
    };
    format!("{}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_labels() {
        assert!(has_next(0, 40, 120));
        assert!(!has_next(80, 40, 120));
        assert_eq!(total_pages(0, 40), 1);
        assert_eq!(total_pages(40, 40), 1);
        assert_eq!(total_pages(41, 40), 2);
        assert_eq!(total_pages(41, 24), 2);
        assert_eq!(total_pages(200, 200), 1);
    }

    #[test]
    fn time_formatting() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(125.9), "2:05");
        assert_eq!(format_time(f64::NAN), "0:00");
    }

    #[test]
    fn cover_srcset_offers_denser_sizes_up_to_the_server_limit() {
        assert_eq!(
            cover_srcset("/api/library/cover-art/abc?size=300&token=t"),
            "/api/library/cover-art/abc?size=300&token=t 1x, /api/library/cover-art/abc?size=600&token=t 2x, \
             /api/library/cover-art/abc?size=900&token=t 3x"
        );
        assert!(
            cover_srcset("/api/library/cover-art/abc?size=1000&token=t")
                .ends_with("size=2048&token=t 3x")
        );
        // Podcast images through the proxy and external URLs keep their one size.
        assert_eq!(cover_srcset("/api/library/cover-art?url=x&size=300"), "");
        assert_eq!(cover_srcset("https://example.org/a.jpg"), "");
        assert_eq!(cover_srcset("/api/library/cover-art/abc?token=t"), "");
    }

    #[test]
    fn cover_urls() {
        assert_eq!(
            cover_url("abc", 80, Some("tok")).as_deref(),
            Some("/api/library/cover-art/abc?size=80&token=tok")
        );
        assert_eq!(cover_url("", 80, Some("tok")), None);
        assert_eq!(cover_url("abc", 80, None), None);
    }
}
