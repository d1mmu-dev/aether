//! The release window and the version chip (upstream `components/whats-new/WhatsNewGate.tsx`,
//! `WhatsNewWindow.tsx` and `useVersionChip.ts`).
//!
//! The server decides what is pending (`GET /api/whats-new/pending`); nothing is recorded in the browser, so a
//! second device still asks. While a release is unread the window opens by itself once the app runs (never during
//! SSR: nothing is fetched there), and the version chip brings it back; otherwise the chip opens `/changelog`.
//! Every text the server sends is drawn as text; links go only to http(s) addresses or this app's own paths
//! (`pages::changelog::present`).
//!
//! Not ported: upstream's action controls (wipe and re-run, re-file, the mood mix's question), which aether's
//! empty catalogue never asks (D-267), the star request and the tab-local `sessionStorage` deferral (kept in memory
//! for the signed-in frame instead). The dialog keeps Tab inside with two focus stops and an `inert` page behind it.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use aether_api_types::releases::{
    ChoiceReply, CurrentReply, DismissReply, OpenReply, PendingReply, Release, ReleaseItem,
    ReleaseLink, ReleaseNote, UpdateStatus,
};
use vertigo::{
    ClickEvent, Computed, DomElement, DomNode, JsJson, KeyDownEvent, Value, bind, dom, get_driver,
    transaction,
};

use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::pages::changelog::present::{self, Block, LinkTarget};
use crate::prefs::Prefs;
use crate::route::Route;
use crate::ui::{BTN_PRIMARY, Ctx, flag, flag_now};

pub const PENDING_PATH: &str = "/api/whats-new/pending";
pub const CURRENT_PATH: &str = "/api/whats-new/current";
pub const OPEN_PATH: &str = "/api/whats-new/open";
pub const UPDATE_STATUS_PATH: &str = "/api/whats-new/update-status";

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The pending fetch of this signed-in frame, shared by the window and the chip (upstream `fetchPending`).
#[derive(Debug, Clone, PartialEq)]
pub enum Pending {
    Loading,
    Ready(Rc<Vec<Release>>),
    Failed,
}

/// What a click on the version chip does (upstream `openWhatsNewOrChangelog`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipAction {
    /// Unread news: the window.
    OpenWindow,
    /// Nothing unread (or the read failed): the permanent changelog.
    Changelog,
    /// The first read has not answered yet: read again and decide then.
    Fetch,
}

pub fn chip_action(pending: &Pending) -> ChipAction {
    match pending {
        Pending::Ready(releases) if !releases.is_empty() => ChipAction::OpenWindow,
        Pending::Ready(_) | Pending::Failed => ChipAction::Changelog,
        Pending::Loading => ChipAction::Fetch,
    }
}

/// The window's one active view (upstream `WindowView`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    List,
    Needs,
    Release(String),
    /// An item, remembering the older release whose page it was opened from.
    Item {
        key: String,
        from: Option<String>,
    },
}

impl View {
    /// Back from an item opened on an older release's page is that page; from anything else, the list.
    pub fn back(&self) -> View {
        match self {
            View::Item {
                from: Some(version),
                ..
            } => View::Release(version.clone()),
            _ => View::List,
        }
    }
}

/// What Escape does in `view`: `None` closes the window, otherwise the view to go back to.
pub fn escape(view: &View) -> Option<View> {
    match view {
        View::List => None,
        page => Some(page.back()),
    }
}

/// An item's tag in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    On,
    Off,
    Done,
}

/// A choice, or an action that runs something or says what closing means: something the listener decides.
pub fn is_decision(item: &ReleaseItem) -> bool {
    match item {
        ReleaseItem::Choice(_) => true,
        ReleaseItem::Action(a) => a.run.is_some() || a.if_closed.is_some(),
        ReleaseItem::Note(_) => false,
    }
}

/// The decisions not settled yet.
pub fn waiting<'a>(
    items: &[&'a ReleaseItem],
    choices: &BTreeMap<String, bool>,
    done: &[String],
) -> Vec<&'a ReleaseItem> {
    items
        .iter()
        .copied()
        .filter(|item| match item {
            ReleaseItem::Choice(c) => !choices.contains_key(&c.key),
            _ => is_decision(item) && !done.iter().any(|d| d == item.key()),
        })
        .collect()
}

/// Choices without an answer: closing then answers no to each.
pub fn unanswered(items: &[&ReleaseItem], choices: &BTreeMap<String, bool>) -> usize {
    items
        .iter()
        .filter(|item| matches!(item, ReleaseItem::Choice(c) if !choices.contains_key(&c.key)))
        .count()
}

pub fn status(
    item: &ReleaseItem,
    choices: &BTreeMap<String, bool>,
    done: &[String],
) -> Option<Status> {
    match item {
        ReleaseItem::Choice(c) => choices
            .get(&c.key)
            .map(|&on| if on { Status::On } else { Status::Off }),
        ReleaseItem::Action(a) if done.contains(&a.key) => Some(Status::Done),
        _ => None,
    }
}

/// The queue after the chip reopened `current`: added once, after the releases already shown.
pub fn merge_current(queue: &[Release], current: &Release) -> Vec<Release> {
    let mut next = queue.to_vec();
    if !next.iter().any(|r| r.version == current.version) {
        next.push(current.clone());
    }
    next
}

/// `/api/whats-new/<version>/<tail>`, the version percent-encoded as one path segment.
pub fn release_path(version: &str, tail: &str) -> String {
    let mut path = String::from("/api/whats-new/");
    for b in version.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            path.push(char::from(b));
        } else {
            path.push_str(&format!("%{b:02X}"));
        }
    }
    path.push('/');
    path.push_str(tail);
    path
}

/// A click that replaces this page (upstream `opensHere`): a modifier opens another tab or window.
fn opens_here(e: &ClickEvent) -> bool {
    !(e.ctrl_key || e.meta_key || e.shift_key || e.alt_key)
}

/// The window's and the chip's state for one signed-in frame. Cheap to clone (all handles).
#[derive(Clone)]
pub struct WhatsNew {
    pub pending: Value<Pending>,
    /// The releases the window shows, oldest first; empty while closed.
    pub queue: Value<Vec<Release>>,
    pub choices: Value<BTreeMap<String, bool>>,
    pub done: Value<Vec<String>>,
    /// A link inside the window was followed: it stays away for this frame until the chip reopens it.
    pub deferred: Value<bool>,
    pub view: Value<View>,
    pub closing: Value<bool>,
    pub close_failed: Value<bool>,
    pub open_count: Value<usize>,
    /// A newer server release, when the server knows one.
    pub update: Value<Option<String>>,
    clicks: Rc<Cell<u32>>,
    open_reads: Rc<Cell<u32>>,
    reopening: Rc<Cell<bool>>,
}

impl Default for WhatsNew {
    fn default() -> Self {
        WhatsNew {
            pending: Value::new(Pending::Loading),
            queue: Value::new(Vec::new()),
            choices: Value::new(BTreeMap::new()),
            done: Value::new(Vec::new()),
            deferred: Value::new(false),
            view: Value::new(View::List),
            closing: Value::new(false),
            close_failed: Value::new(false),
            open_count: Value::new(0),
            update: Value::new(None),
            clicks: Rc::new(Cell::new(0)),
            open_reads: Rc::new(Cell::new(0)),
            reopening: Rc::new(Cell::new(false)),
        }
    }
}

#[derive(serde::Serialize)]
struct ChoiceBody<'a> {
    key: &'a str,
    enabled: bool,
}

impl WhatsNew {
    /// Whether the window is up: something to show and not put off.
    pub fn is_shown(&self) -> Computed<bool> {
        let (queue, deferred) = (self.queue.clone(), self.deferred.clone());
        Computed::from(move |c| !queue.get(c).is_empty() && !deferred.get(c))
    }

    /// Reads what is pending, the open count and the update status, once, in the browser only. Answers of a
    /// replaced session never arrive (`ApiClient` fences them by token).
    pub fn start(&self, ctx: &Ctx) {
        let wn = self;
        if !get_driver().is_browser() {
            return;
        }
        get_driver().spawn(bind!(ctx, wn, async move {
            match ctx.client.get::<PendingReply>(PENDING_PATH).await {
                Ok(reply) => wn.received(reply.releases),
                // Never block the app on this: it stays pending and appears next time.
                Err(_) => wn.pending.set(Pending::Failed),
            }
        }));
        self.refresh_open(ctx);
        get_driver().spawn(bind!(ctx, wn, async move {
            if let Ok(status) = ctx.client.get::<UpdateStatus>(UPDATE_STATUS_PATH).await {
                wn.update.set(status.latest.filter(|_| status.has_update));
            }
        }));
    }

    fn received(&self, releases: Vec<Release>) {
        if transaction(|c| self.queue.get(c)).is_empty() {
            self.queue.set(releases.clone());
        }
        self.pending.set(Pending::Ready(Rc::new(releases)));
    }

    /// Counts again what releases asked that the server cannot see done; only the newest read is kept.
    fn refresh_open(&self, ctx: &Ctx) {
        let wn = self;
        let read = self.open_reads.get().wrapping_add(1);
        self.open_reads.set(read);
        get_driver().spawn(bind!(ctx, wn, async move {
            if let Ok(reply) = ctx.client.get::<OpenReply>(OPEN_PATH).await
                && wn.open_reads.get() == read
            {
                wn.open_count.set(reply.count);
            }
        }));
    }

    /// The version chip and the phone menu's entry: unread news opens the window, otherwise `/changelog`.
    pub fn chip_click(&self, ctx: &Ctx) {
        let wn = self;
        let click = self.clicks.get().wrapping_add(1);
        self.clicks.set(click);
        match chip_action(&transaction(|c| self.pending.get(c))) {
            ChipAction::OpenWindow => self.reopen(ctx),
            ChipAction::Changelog => ctx.router.set(Route::Changelog),
            ChipAction::Fetch => {
                get_driver().spawn(bind!(ctx, wn, async move {
                    let reply = ctx.client.get::<PendingReply>(PENDING_PATH).await;
                    // A later click decides instead.
                    if wn.clicks.get() != click {
                        return;
                    }
                    match reply {
                        Ok(reply) if !reply.releases.is_empty() => {
                            wn.received(reply.releases);
                            wn.reopen(&ctx);
                        }
                        Ok(reply) => {
                            wn.received(reply.releases);
                            ctx.router.set(Route::Changelog);
                        }
                        Err(_) => ctx.router.set(Route::Changelog),
                    }
                }));
            }
        }
    }

    /// Brings the window up with the current release and its answers so far (upstream `reopen`).
    fn reopen(&self, ctx: &Ctx) {
        let wn = self;
        if self.reopening.replace(true) {
            return;
        }
        get_driver().spawn(bind!(ctx, wn, async move {
            match ctx.client.get::<CurrentReply>(CURRENT_PATH).await {
                Ok(current) => {
                    let mut choices = current.answers;
                    choices.extend(transaction(|c| wn.choices.get(c)));
                    wn.choices.set(choices);
                    let mut done = transaction(|c| wn.done.get(c));
                    for key in current.done {
                        if !done.contains(&key) {
                            done.push(key);
                        }
                    }
                    wn.done.set(done);
                    let queue = transaction(|c| wn.queue.get(c));
                    wn.queue.set(merge_current(&queue, &current.release));
                    wn.deferred.set(false);
                }
                Err(_) => ctx.notify(ctx.prefs.now(Msg::WhatsNewOpenFailed)),
            }
            wn.reopening.set(false);
        }));
    }

    /// Done closes what the window showed, once the server has it; a failure keeps the window open.
    pub fn close(&self, ctx: &Ctx) {
        let wn = self;
        if transaction(|c| self.closing.get(c)) {
            return;
        }
        self.closing.set(true);
        self.close_failed.set(false);
        let versions: Vec<String> = transaction(|c| self.queue.get(c))
            .into_iter()
            .map(|r| r.version)
            .collect();
        get_driver().spawn(bind!(ctx, wn, async move {
            for version in versions {
                let path = release_path(&version, "dismiss");
                if ctx.client.post_empty::<DismissReply>(&path).await.is_err() {
                    wn.closing.set(false);
                    wn.close_failed.set(true);
                    return;
                }
            }
            // A later chip click must not bring the window back from the first read.
            wn.pending.set(Pending::Ready(Rc::new(Vec::new())));
            wn.queue.set(Vec::new());
            wn.view.set(View::List);
            wn.closing.set(false);
            wn.refresh_open(&ctx);
        }));
    }

    /// An explicit answer, shown at once and taken back if the server refuses it.
    pub fn answer(&self, ctx: &Ctx, version: String, key: String, enabled: bool) {
        let wn = self;
        self.choices.change(|c| {
            c.insert(key.clone(), enabled);
        });
        get_driver().spawn(bind!(ctx, wn, async move {
            let path = release_path(&version, "choice");
            let body = ChoiceBody { key: &key, enabled };
            match ctx.client.post::<_, ChoiceReply>(&path, &body).await {
                Ok(_) => wn.refresh_open(&ctx),
                Err(_) => {
                    wn.choices.change(|c| {
                        c.remove(&key);
                    });
                    ctx.notify(ctx.prefs.now(Msg::WhatsNewChoiceFailed));
                }
            }
        }));
    }

    pub fn actions(&self, ctx: &Ctx) -> Actions {
        let wn = self;
        Actions {
            close: Rc::new(bind!(ctx, wn, || wn.close(&ctx))),
            answer: Rc::new(bind!(
                ctx,
                wn,
                |version: String, key: String, enabled: bool| {
                    wn.answer(&ctx, version, key, enabled)
                }
            )),
            defer: Rc::new(bind!(wn, || wn.deferred.set(true))),
        }
    }
}

/// What the window asks of its owner.
#[derive(Clone)]
pub struct Actions {
    /// Done, Close, the close button or Escape on the list.
    pub close: Rc<dyn Fn()>,
    /// `(version, key, enabled)`.
    pub answer: Rc<dyn Fn(String, String, bool)>,
    /// A plain click on a link to a page of the app.
    pub defer: Rc<dyn Fn()>,
}

/// The window while there is something to show and it was not put off; nothing otherwise.
pub fn gate(prefs: &Prefs, wn: &WhatsNew, actions: &Actions) -> DomNode {
    let shown = {
        let (wn, is_shown) = (wn.clone(), wn.is_shown());
        Computed::from(move |c| is_shown.get(c).then(|| wn.queue.get(c)))
    };
    shown.render_value(bind!(prefs, wn, actions, |queue: Option<Vec<Release>>| {
        match queue {
            Some(queue) => window(&prefs, &wn, &actions, Rc::new(queue)),
            None => dom! { <span class="hidden" /> },
        }
    }))
}

/// What the list and the page beside it are drawn from.
#[derive(Clone, PartialEq)]
struct Snapshot {
    view: View,
    choices: BTreeMap<String, bool>,
    done: Vec<String>,
}

/// Everything the window draws, for one queue.
#[derive(Clone)]
struct Win {
    prefs: Prefs,
    wn: WhatsNew,
    actions: Actions,
    releases: Rc<Vec<Release>>,
}

impl Win {
    fn newest(&self) -> &Release {
        // `gate` draws the window only for a non-empty queue.
        self.releases.last().expect("a shown queue is never empty")
    }

    fn items(&self) -> Vec<&ReleaseItem> {
        self.releases.iter().flat_map(|r| r.items.iter()).collect()
    }

    fn version_of(&self, key: &str) -> String {
        self.releases
            .iter()
            .find(|r| r.items.iter().any(|i| i.key() == key))
            .unwrap_or_else(|| self.newest())
            .version
            .clone()
    }

    fn go(&self, view: View) -> impl Fn(ClickEvent) + 'static {
        let target = self.wn.view.clone();
        move |_| target.set(view.clone())
    }
}

fn window(prefs: &Prefs, wn: &WhatsNew, actions: &Actions, releases: Rc<Vec<Release>>) -> DomNode {
    let win = Win {
        prefs: prefs.clone(),
        wn: wn.clone(),
        actions: actions.clone(),
        releases,
    };
    let snapshot = {
        let wn = wn.clone();
        Computed::from(move |c| Snapshot {
            view: wn.view.get(c),
            choices: wn.choices.get(c),
            done: wn.done.get(c),
        })
    };
    let page_open = wn.view.to_computed().map(|v| v != View::List);
    let list_class = page_open.map(|open| {
        if open {
            "min-h-0 overflow-y-auto px-5 sm:px-6 py-6 border-t lg:border-t-0 lg:border-r border-white/10 lg:flex-[0.9] hidden lg:block"
        } else {
            "min-h-0 overflow-y-auto px-5 sm:px-6 py-6 border-t lg:border-t-0 lg:border-r border-white/10 lg:flex-[0.9] flex-1"
        }
        .to_owned()
    });
    let content_class = page_open.map(|open| {
        if open {
            "min-h-0 overflow-y-auto px-5 sm:px-6 py-6 flex-1 block"
        } else {
            "min-h-0 overflow-y-auto px-5 sm:px-6 py-6 flex-1 block max-h-[38vh] lg:max-h-none"
        }
        .to_owned()
    });
    let list = snapshot.render_value(bind!(win, |s: Snapshot| list_view(&win, &s)));
    let content = snapshot.render_value(bind!(win, |s: Snapshot| content_view(&win, &s)));
    let close = bind!(win, |_| (win.actions.close)());
    let closing = flag(wn.closing.to_computed());
    let close_glyph = wn.closing.render_value(|busy| {
        if busy {
            icon("loader-circle", "w-5 h-5 animate-spin")
        } else {
            icon("x", "w-5 h-5")
        }
    });
    let panel = dom! {
        <div class="w-full sm:max-w-5xl max-h-[92vh] sm:max-h-[88vh] flex flex-col bg-[var(--bg-secondary)] border border-white/10 rounded-t-2xl sm:rounded-2xl overflow-hidden animate-rise">
            <header class="shrink-0 px-5 sm:px-6 pt-4 sm:pt-6 pb-4 sm:pb-5 border-b border-white/10 flex items-start justify-between gap-4">
                <div class="flex flex-col gap-3 min-w-0">
                    <h2 id="whats-new-title" class="text-xl sm:text-2xl font-bold tracking-tight text-white text-balance">{win.newest().title.clone()}</h2>
                </div>
                <button type="button" on_click={close.clone()} disabled={closing.clone()} aria-label={prefs.text(Msg::Close)} data-testid="whatsnew-close"
                    class="shrink-0 -mr-2 p-2 rounded-full text-[var(--text-secondary)] hover:text-white hover:bg-white/10 transition-colors disabled:opacity-50">
                    {close_glyph}
                </button>
            </header>
            <div class="flex-1 min-h-0 flex flex-col-reverse lg:flex-row">
                <div class={list_class}>{list}</div>
                <div class={content_class}>{content}</div>
            </div>
            {footer(&win)}
        </div>
    };
    let on_key = bind!(win, |event: KeyDownEvent| {
        if event.key != "Escape" {
            return false;
        }
        match escape(&transaction(|c| win.wn.view.get(c))) {
            None => (win.actions.close)(),
            Some(back) => win.wn.view.set(back),
        }
        true
    });
    // Focus starts on Done once the window is drawn (upstream `useDialog`).
    if get_driver().is_browser() {
        get_driver().spawn(async {
            get_driver().next_paint().await;
            focus(DONE);
        });
    }
    DomElement::new("div")
        .attr_static(
            "class",
            "fixed inset-0 z-(--z-modal) flex items-end sm:items-center justify-center bg-black/70 p-0 sm:p-6 animate-fade-soft",
        )
        .attr_static("role", "dialog")
        .attr_static("aria-modal", "true")
        .attr_static("aria-labelledby", "whats-new-title")
        .attr_static("data-testid", "whatsnew-window")
        .on_key_down(on_key)
        .child(focus_edge("start", DONE))
        .child(panel)
        .child(focus_edge("end", CLOSE))
        .into()
}

const DONE: &str = "[data-testid=whatsnew-done]";
const CLOSE: &str = "[data-testid=whatsnew-close]";

/// Moves focus to the window's element matching `selector`.
fn focus(selector: &str) {
    get_driver()
        .dom_access()
        .root("document")
        .call("querySelector", vec![JsJson::String(selector.to_owned())])
        .call("focus", vec![])
        .exec();
}

/// An invisible stop at either end of the window: Tab past the last control lands on the first and Shift+Tab
/// before the first on the last (upstream `useDialog`); the page behind is `inert` meanwhile (`shell::frame`).
fn focus_edge(edge: &'static str, target: &'static str) -> DomNode {
    DomElement::new("span")
        .attr_static("tabindex", "0")
        .attr_static("aria-hidden", "true")
        .attr_static("data-focus-edge", edge)
        .on_focus(move || focus(target))
        .into()
}

fn footer(win: &Win) -> DomNode {
    let state = {
        let wn = win.wn.clone();
        Computed::from(move |c| (wn.choices.get(c), wn.done.get(c), wn.close_failed.get(c)))
    };
    let note = state.render_value(bind!(win, |(choices, done, failed): (
        BTreeMap<String, bool>,
        Vec<String>,
        bool
    )| {
        let prefs = &win.prefs;
        if failed {
            return dom! {
                <p class="text-xs text-danger-light" data-testid="whatsnew-close-error" role="alert">{prefs.text(Msg::WhatsNewSaveFailed)}</p>
            };
        }
        let items = win.items();
        let open = waiting(&items, &choices, &done);
        let Some(first) = open.first() else {
            return dom! { <p class="text-xs text-[var(--text-muted)]">{prefs.text(Msg::WhatsNewEscHint)}</p> };
        };
        let (n, title) = (open.len(), first.title().to_owned());
        let label = prefs.format(move |l| i18n::whats_new_waiting(l, n, &title));
        dom! {
            <p class="text-xs leading-relaxed text-[var(--text-muted)]">
                <button type="button" on_click={win.go(View::Needs)} data-testid="whatsnew-waiting"
                    class="text-white underline underline-offset-4 decoration-white/30 hover:decoration-white">{label}</button>
                <span class="hidden sm:inline">". "{prefs.text(Msg::WhatsNewStaysAsIs)}</span>
            </p>
        }
    }));
    let label = {
        let (wn, locale, items) = (
            win.wn.clone(),
            win.prefs.locale.clone(),
            Rc::new(win.items().into_iter().cloned().collect::<Vec<_>>()),
        );
        Computed::from(move |c| {
            let msg = if wn.closing.get(c) {
                Msg::WhatsNewSaving
            } else {
                let refs: Vec<&ReleaseItem> = items.iter().collect();
                if unanswered(&refs, &wn.choices.get(c)) > 0 {
                    Msg::Close
                } else {
                    Msg::WhatsNewDone
                }
            };
            msg.text(locale.get(c)).to_owned()
        })
    };
    let close = bind!(win, |_| (win.actions.close)());
    dom! {
        <footer class="shrink-0 px-5 sm:px-6 py-4 border-t border-white/10 flex items-center justify-between gap-4">
            <div class="min-w-0">{note}</div>
            <button type="button" on_click={close} disabled={flag(win.wn.closing.to_computed())} data-testid="whatsnew-done"
                class={format!("{BTN_PRIMARY} shrink-0")}>{label}</button>
        </footer>
    }
}

fn hidden() -> DomNode {
    dom! { <span class="hidden" /> }
}

fn list_view(win: &Win, s: &Snapshot) -> DomNode {
    let prefs = &win.prefs;
    let newest = win.newest();
    let (decisions, changes): (Vec<&ReleaseItem>, Vec<&ReleaseItem>) =
        newest.items.iter().partition(|i| is_decision(i));
    let older: Vec<&Release> = win.releases[..win.releases.len() - 1]
        .iter()
        .rev()
        .collect();
    let older_view = if older.is_empty() {
        hidden()
    } else {
        let rows: Vec<DomNode> = older.iter().map(|r| older_row(win, r)).collect();
        let defer = win.actions.defer.clone();
        let follow = move |e: ClickEvent| {
            if opens_here(&e) {
                defer();
            }
        };
        dom! {
            <div class="flex flex-col gap-1">
                <h4 class="text-sm font-medium text-[var(--text-secondary)]">{prefs.text(Msg::WhatsNewBeforeThis)}</h4>
                <ul class="-mx-3 flex flex-col">{..rows}</ul>
                <p class="pt-1 text-xs text-[var(--text-muted)]">
                    <a href={Route::Changelog.to_string()} on_click={follow}
                        class="text-[var(--text-secondary)] underline underline-offset-4 decoration-white/20 hover:text-white hover:decoration-white/50">
                        {prefs.text(Msg::WhatsNewFullHistory)}
                    </a>
                </p>
            </div>
        }
    };
    dom! {
        <section aria-labelledby="whats-new-list" class="flex flex-col gap-5">
            <h3 id="whats-new-list" class="text-base font-semibold text-white">{prefs.text(Msg::WhatsNewInThisRelease)}</h3>
            {group(win, s, Msg::WhatsNewNeedsYou, &decisions, None)}
            {group(win, s, Msg::WhatsNewWhatChanged, &changes, None)}
            {older_view}
        </section>
    }
}

fn older_row(win: &Win, r: &Release) -> DomNode {
    let note = match &r.note {
        Some(note) => {
            let from = note.from.clone();
            let text = win
                .prefs
                .format(move |l| i18n::whats_new_older_note(l, &from));
            dom! { <span class="font-normal text-[var(--text-secondary)]">{text}</span> }
        }
        None => hidden(),
    };
    dom! {
        <li>
            <button type="button" data-release={r.version.clone()} on_click={win.go(View::Release(r.version.clone()))}
                class="group w-full rounded-lg px-3 py-2.5 flex items-center gap-3 text-left transition-colors hover:bg-white/[0.06]">
                <span class="min-w-0 flex-1">
                    <span class="text-sm font-medium text-white">{r.title.clone()}{note}</span>
                    <span class="mt-0.5 block text-sm leading-snug text-[var(--text-muted)]">{r.summary.clone()}</span>
                </span>
                {icon("chevron-right", "w-4 h-4 shrink-0 text-[var(--text-muted)] transition-transform group-hover:translate-x-0.5")}
            </button>
        </li>
    }
}

fn group(
    win: &Win,
    s: &Snapshot,
    label: Msg,
    items: &[&ReleaseItem],
    from: Option<&str>,
) -> DomNode {
    if items.is_empty() {
        return hidden();
    }
    let rows: Vec<DomNode> = items
        .iter()
        .map(|item| item_row(win, s, item, from))
        .collect();
    dom! {
        <div class="flex flex-col gap-1">
            <h4 class="text-sm font-medium text-[var(--text-secondary)]">{win.prefs.text(label)}</h4>
            <ul class="-mx-3 flex flex-col">{..rows}</ul>
        </div>
    }
}

fn item_row(win: &Win, s: &Snapshot, item: &ReleaseItem, from: Option<&str>) -> DomNode {
    let key = item.key().to_owned();
    let current = matches!(&s.view, View::Item { key: k, .. } if *k == key);
    let tag = match status(item, &s.choices, &s.done) {
        Some(st) => {
            let msg = match st {
                Status::On => Msg::WhatsNewOn,
                Status::Off => Msg::WhatsNewOff,
                Status::Done => Msg::WhatsNewDone,
            };
            dom! { <span class="shrink-0 text-xs text-[var(--text-muted)]" data-testid="whatsnew-item-status">{win.prefs.text(msg)}</span> }
        }
        None => hidden(),
    };
    let class = if current {
        "group w-full rounded-lg px-3 py-3 flex items-center gap-3 text-left transition-colors hover:bg-white/[0.06] bg-white/[0.13] ring-1 ring-inset ring-white/[0.07]"
    } else {
        "group w-full rounded-lg px-3 py-3 flex items-center gap-3 text-left transition-colors hover:bg-white/[0.06]"
    };
    let open = win.go(View::Item {
        key: key.clone(),
        from: from.map(str::to_owned),
    });
    dom! {
        <li>
            <button type="button" data-item={key} aria-current={flag_now(current)} on_click={open} class={class}>
                <span class="min-w-0 flex-1">
                    <span class="flex items-baseline justify-between gap-3">
                        <span class="text-sm font-medium text-white">{item.title().to_owned()}</span>
                        {tag}
                    </span>
                    <span class="mt-0.5 block text-sm leading-snug text-[var(--text-secondary)]">{item.summary().to_owned()}</span>
                </span>
                {icon("chevron-right", "w-4 h-4 shrink-0 text-[var(--text-muted)] transition-transform group-hover:translate-x-0.5")}
            </button>
        </li>
    }
}

fn content_view(win: &Win, s: &Snapshot) -> DomNode {
    match &s.view {
        View::Item { key, .. } => match win.items().into_iter().find(|i| i.key() == key) {
            Some(item) => item_page(win, s, item),
            None => intro(win),
        },
        View::Release(version) => match win.releases.iter().find(|r| r.version == *version) {
            Some(r) => release_page(win, s, r),
            None => intro(win),
        },
        View::Needs => needs_page(win, s),
        View::List => intro(win),
    }
}

/// The newest release's note, or its summary.
fn intro(win: &Win) -> DomNode {
    let newest = win.newest();
    match &newest.note {
        Some(note) => note_section(win, &newest.version, note),
        None => dom! {
            <section class="flex flex-col gap-4 max-w-prose">
                <p class="text-[0.9375rem] leading-relaxed text-[var(--text-secondary)]">{newest.summary.clone()}</p>
                <p class="text-sm text-[var(--text-muted)]">{win.prefs.text(Msg::WhatsNewPickOne)}</p>
            </section>
        },
    }
}

fn note_section(win: &Win, version: &str, note: &ReleaseNote) -> DomNode {
    let from = note.from.clone();
    let heading = win
        .prefs
        .format(move |l| i18n::changelog_note_from(l, &from));
    let id = format!("whats-new-note-{version}");
    dom! {
        <section aria-labelledby={id.clone()} class="flex flex-col gap-4" data-testid="whatsnew-note">
            <h3 id={id} class="text-base font-semibold text-white">{heading}</h3>
            <div class="flex flex-col gap-4">{..body_nodes(&note.body)}</div>
            <p class="pt-1 text-[0.9375rem] font-medium text-white">{note.from.clone()}</p>
        </section>
    }
}

fn back_button(win: &Win, back: View) -> DomNode {
    dom! {
        <button type="button" data-back="true" on_click={win.go(back)}
            class="-ml-2 self-start min-h-9 py-1.5 pl-1 pr-3 rounded-lg flex items-center gap-1 text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/5 transition-colors">
            {icon("chevron-left", "w-4 h-4")}
            {win.prefs.text(Msg::WhatsNewBack)}
        </button>
    }
}

fn item_page(win: &Win, s: &Snapshot, item: &ReleaseItem) -> DomNode {
    let links = item
        .links()
        .map(|links| links_view(win, links))
        .unwrap_or_else(hidden);
    dom! {
        <section aria-labelledby="whats-new-item" class="flex flex-col gap-5 max-w-prose" data-testid="whatsnew-item">
            {back_button(win, s.view.back())}
            <h3 id="whats-new-item" class="text-xl font-semibold tracking-tight text-white text-balance">{item.title().to_owned()}</h3>
            <div class="flex flex-col gap-4">{..body_nodes(item_body(item))}</div>
            {controls(win, s, item)}
            {links}
        </section>
    }
}

fn item_body(item: &ReleaseItem) -> &str {
    match item {
        ReleaseItem::Note(i) => &i.body,
        ReleaseItem::Action(i) => &i.body,
        ReleaseItem::Choice(i) => &i.body,
    }
}

fn release_page(win: &Win, s: &Snapshot, r: &Release) -> DomNode {
    let note = r
        .note
        .as_ref()
        .map(|note| note_section(win, &r.version, note))
        .unwrap_or_else(hidden);
    let items: Vec<&ReleaseItem> = r.items.iter().collect();
    dom! {
        <section aria-labelledby="whats-new-release" class="flex flex-col gap-5 max-w-prose">
            {back_button(win, View::List)}
            <h3 id="whats-new-release" class="text-xl font-semibold tracking-tight text-white text-balance">{r.title.clone()}</h3>
            {note}
            {group(win, s, Msg::WhatsNewWhatChanged, &items, Some(&r.version))}
        </section>
    }
}

fn needs_page(win: &Win, s: &Snapshot) -> DomNode {
    let items = win.items();
    let rows: Vec<DomNode> = waiting(&items, &s.choices, &s.done)
        .into_iter()
        .map(|item| {
            dom! {
                <div class="flex flex-col gap-3 pt-5 border-t border-white/10">
                    <h4 class="text-base font-semibold text-white">{item.title().to_owned()}</h4>
                    <div class="flex flex-col gap-4">{..body_nodes(item_body(item))}</div>
                    {controls(win, s, item)}
                </div>
            }
        })
        .collect();
    dom! {
        <section aria-labelledby="whats-new-needs-page" class="flex flex-col gap-5 max-w-prose">
            {back_button(win, View::List)}
            <h3 id="whats-new-needs-page" class="text-xl font-semibold tracking-tight text-white text-balance">{win.prefs.text(Msg::WhatsNewNeedsYou)}</h3>
            {..rows}
        </section>
    }
}

/// An item's own controls: a choice's two answers; for an action only what closing means (its control is not
/// ported, see the module note).
fn controls(win: &Win, s: &Snapshot, item: &ReleaseItem) -> DomNode {
    let prefs = &win.prefs;
    match item {
        ReleaseItem::Choice(c) => {
            let discloses = match &c.discloses {
                Some(text) => dom! {
                    <p class="text-sm leading-relaxed text-[var(--text-secondary)] max-w-[62ch]">
                        <span class="text-white">{prefs.text(Msg::WhatsNewLeaves)}</span>
                        {text.clone()}
                    </p>
                },
                None => hidden(),
            };
            let answer = s.choices.get(&c.key).copied();
            let unanswered = if answer.is_none() {
                dom! { <p class="text-sm text-[var(--text-muted)] max-w-[62ch]">{prefs.text(Msg::WhatsNewStaysOff)}</p> }
            } else {
                hidden()
            };
            let version = win.version_of(&c.key);
            dom! {
                <div class="flex flex-col gap-3">
                    {discloses}
                    <div class="flex gap-2">
                        {choice_button(win, &version, &c.key, true, answer == Some(true))}
                        {choice_button(win, &version, &c.key, false, answer == Some(false))}
                    </div>
                    {unanswered}
                </div>
            }
        }
        ReleaseItem::Action(a) => match &a.if_closed {
            Some(text) if !s.done.contains(&a.key) => dom! {
                <p class="text-sm text-[var(--text-muted)] max-w-[62ch]">{text.clone()}</p>
            },
            _ => hidden(),
        },
        ReleaseItem::Note(_) => hidden(),
    }
}

/// Upstream `ChoiceButton`: brand-filled with a tick once chosen.
fn choice_button(win: &Win, version: &str, key: &str, enabled: bool, selected: bool) -> DomNode {
    let (label, testid) = if enabled {
        (Msg::WhatsNewTurnOn, "whatsnew-choice-on")
    } else {
        (Msg::WhatsNewNoThanks, "whatsnew-choice-off")
    };
    let class = if selected {
        "h-11 px-4 rounded-lg text-sm font-medium transition-colors flex items-center gap-2 disabled:opacity-60 bg-brand text-black"
    } else {
        "h-11 px-4 rounded-lg text-sm font-medium transition-colors flex items-center gap-2 disabled:opacity-60 bg-white/[0.04] text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.08]"
    };
    let tick = if selected {
        icon("check", "w-4 h-4")
    } else {
        hidden()
    };
    let click = {
        let (answer, version, key) = (
            win.actions.answer.clone(),
            version.to_owned(),
            key.to_owned(),
        );
        move |_| answer(version.clone(), key.clone(), enabled)
    };
    dom! {
        <button type="button" aria-pressed={selected.to_string()} data-testid={testid} on_click={click} class={class}>
            {tick}
            {win.prefs.text(label)}
        </button>
    }
}

/// Upstream `ReleaseLinks` in the window: a page of the app puts the window off; web addresses open a new tab.
fn links_view(win: &Win, links: &[ReleaseLink]) -> DomNode {
    const BUTTON: &str = "min-h-11 py-2.5 px-4 rounded-lg bg-white/[0.06] hover:bg-white/[0.1] text-white text-sm font-medium flex items-center gap-2 transition-colors";
    let links: Vec<DomNode> = links
        .iter()
        .filter_map(|link| {
            let label = link.label.clone();
            Some(match present::link_target(&link.href)? {
                LinkTarget::External(href) => dom! {
                    <a href={href} target="_blank" rel="noopener noreferrer" class={BUTTON} data-testid="whatsnew-link">
                        {label}
                        {icon("chevron-right", "w-4 h-4")}
                    </a>
                },
                LinkTarget::Internal(href) => {
                    let defer = win.actions.defer.clone();
                    let follow = move |e: ClickEvent| {
                        if opens_here(&e) {
                            defer();
                        }
                    };
                    dom! {
                        <a href={href} on_click={follow} class={BUTTON} data-testid="whatsnew-link">
                            {label}
                            {icon("chevron-right", "w-4 h-4")}
                        </a>
                    }
                }
            })
        })
        .collect();
    if links.is_empty() {
        return hidden();
    }
    dom! { <div class="flex flex-wrap gap-2">{..links}</div> }
}

/// Upstream `ReleaseBody` at the window's reading size: paragraphs and `- ` lists, as text.
fn body_nodes(text: &str) -> Vec<DomNode> {
    present::body_blocks(text)
        .into_iter()
        .map(|block| match block {
            Block::Paragraph(p) => dom! {
                <p class="text-[0.9375rem] leading-relaxed text-[var(--text-secondary)] max-w-[62ch]">{p}</p>
            },
            Block::List(lines) => {
                let lines: Vec<DomNode> = lines
                    .into_iter()
                    .map(|l| dom! { <li class="pl-1 text-[0.9375rem] leading-relaxed text-[var(--text-secondary)]">{l}</li> })
                    .collect();
                dom! { <ul class="flex flex-col gap-2 pl-5 list-disc marker:text-brand">{..lines}</ul> }
            }
        })
        .collect()
}

/// The chip's accessible name and tooltip, following the language, the update and the open count.
fn chip_texts(prefs: &Prefs, wn: &WhatsNew) -> (Computed<String>, Computed<String>) {
    let label = {
        let (locale, update, open) = (
            prefs.locale.clone(),
            wn.update.clone(),
            wn.open_count.clone(),
        );
        Computed::from(move |c| {
            i18n::whats_new_chip_label(
                locale.get(c),
                VERSION,
                update.get(c).as_deref(),
                open.get(c),
            )
        })
    };
    let title = {
        let (locale, update) = (prefs.locale.clone(), wn.update.clone());
        Computed::from(move |c| {
            i18n::whats_new_chip_title(locale.get(c), VERSION, update.get(c).as_deref())
        })
    };
    (label, title)
}

/// `· N open` while something is owed.
fn open_badge(prefs: &Prefs, wn: &WhatsNew, class: &'static str) -> DomNode {
    let state = {
        let (locale, open) = (prefs.locale.clone(), wn.open_count.clone());
        Computed::from(move |c| (locale.get(c), open.get(c)))
    };
    state.render_value(move |(locale, n): (crate::i18n::Locale, usize)| {
        if n == 0 {
            return hidden();
        }
        dom! { <span class={class} data-testid="version-chip-open">{i18n::whats_new_open(locale, n)}</span> }
    })
}

/// The amber dot of an available update.
fn update_dot(wn: &WhatsNew, class: &'static str) -> DomNode {
    wn.update.to_computed().render_value(move |update| match update {
        Some(_) => dom! { <span aria-hidden="true" class={class} data-testid="version-chip-update"></span> },
        None => hidden(),
    })
}

/// The version beside the logo (upstream `TopBar` chip).
pub fn chip(prefs: &Prefs, wn: &WhatsNew, on_click: Rc<dyn Fn()>) -> DomNode {
    let (label, title) = chip_texts(prefs, wn);
    let click = move |_| on_click();
    dom! {
        <button type="button" on_click={click} aria-label={label} title={title} data-testid="version-chip"
            class="relative ml-2 px-1.5 py-0.5 text-micro font-medium text-brand/80 bg-brand/[0.06] rounded border border-brand/25 transition-colors hover:text-brand hover:bg-brand/10 hover:border-brand/50 focus-visible:outline-2 focus-visible:outline-brand">
            {format!("v{VERSION}")}
            {open_badge(prefs, wn, "ml-1 text-brand")}
            {update_dot(wn, "absolute -top-1 -right-1 w-2 h-2 rounded-full bg-warning ring-2 ring-[var(--bg-primary)]")}
        </button>
    }
}

/// The phone menu's "What's new in vX" row above Sign out (upstream `MobileSidebar`).
pub fn menu_entry(prefs: &Prefs, wn: &WhatsNew, on_click: Rc<dyn Fn()>) -> DomNode {
    let (label, title) = chip_texts(prefs, wn);
    let text = prefs.format(|l| i18n::whats_new_in(l, VERSION));
    let click = move |_| on_click();
    dom! {
        <button type="button" on_click={click} aria-label={label} title={title} data-testid="drawer-whats-new"
            class="w-full flex items-center gap-3 px-3 py-3 rounded-lg text-[var(--text-muted)] hover:text-white hover:bg-white/5 transition-colors duration-200">
            <span class="relative text-sm">
                {text}
                {open_badge(prefs, wn, "ml-1 text-brand/80")}
                {update_dot(wn, "absolute -top-1 -right-3 w-2 h-2 rounded-full bg-warning")}
            </span>
        </button>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::codec::{decode, value_to_js};
    use crate::auth::MemoryStorage;
    use crate::i18n::Locale;
    use aether_api_types::releases::{
        ActionItem, CurrentReply, NoteItem, PendingReply, ReleaseLink, ReleaseNote,
    };
    use vertigo::dev::inspect::{DomDebugFragment, log_start};

    const PENDING: &str = include_str!(
        "../../aether-api-types/tests/fixtures/m5b_heads_whats_new_pending_response.json"
    );
    const CURRENT: &str = include_str!(
        "../../aether-api-types/tests/fixtures/m5b_heads_whats_new_current_response.json"
    );
    const VERSION: &str = env!("CARGO_PKG_VERSION");

    fn pending() -> Vec<Release> {
        let reply: PendingReply =
            decode(value_to_js(serde_json::from_str(PENDING).unwrap())).unwrap();
        reply.releases
    }

    fn prefs() -> Prefs {
        Prefs::new(Rc::new(MemoryStorage::default()), None)
    }

    fn noop() -> Actions {
        Actions {
            close: Rc::new(|| {}),
            answer: Rc::new(|_, _, _| {}),
            defer: Rc::new(|| {}),
        }
    }

    /// Draws `view` mounted in a parent: a root `render_value` draws nothing until it has one.
    fn draw(view: impl FnOnce() -> DomNode) -> DomDebugFragment {
        log_start();
        let node: DomNode = DomElement::new("div").child(view()).into();
        let fragment = DomDebugFragment::from_log();
        drop(node);
        fragment
    }

    fn count(f: &DomDebugFragment, attr: &'static str, value: &str) -> usize {
        f.map
            .values()
            .filter(|n| n.attrs.get(&attr.into()).is_some_and(|v| v == value))
            .count()
    }

    fn attr(f: &DomDebugFragment, testid: &str, attr: &'static str) -> Option<String> {
        f.map
            .values()
            .find(|n| {
                n.attrs
                    .get(&"data-testid".into())
                    .is_some_and(|v| v == testid)
            })
            .and_then(|n| n.attrs.get(&attr.into()).cloned())
    }

    fn texts(f: &DomDebugFragment) -> Vec<String> {
        f.map.values().filter_map(|n| n.text.clone()).collect()
    }

    fn has(f: &DomDebugFragment, text: &str) -> bool {
        texts(f).iter().any(|t| t == text)
    }

    fn tags(f: &DomDebugFragment) -> Vec<String> {
        f.map.values().map(|n| n.name.as_str().to_owned()).collect()
    }

    fn shown(releases: Vec<Release>) -> WhatsNew {
        let wn = WhatsNew::default();
        wn.pending.set(Pending::Ready(Rc::new(releases.clone())));
        wn.queue.set(releases);
        wn
    }

    fn release(version: &str, title: &str) -> Release {
        Release {
            version: version.into(),
            title: title.into(),
            summary: format!("{title} summary"),
            date: "2026-10-01".into(),
            note: None,
            items: vec![ReleaseItem::Note(NoteItem {
                key: format!("{version}.note"),
                title: format!("{title} note"),
                summary: "s".into(),
                body: "b".into(),
                ..Default::default()
            })],
        }
    }

    #[test]
    fn the_chip_opens_the_window_only_for_unread_news() {
        assert_eq!(
            chip_action(&Pending::Ready(Rc::new(pending()))),
            ChipAction::OpenWindow
        );
        assert_eq!(
            chip_action(&Pending::Ready(Rc::new(Vec::new()))),
            ChipAction::Changelog
        );
        assert_eq!(chip_action(&Pending::Failed), ChipAction::Changelog);
        assert_eq!(chip_action(&Pending::Loading), ChipAction::Fetch);
    }

    #[test]
    fn choices_and_owed_actions_wait_until_settled() {
        let release = &pending()[0];
        let items: Vec<&ReleaseItem> = release.items.iter().collect();
        let (note, choice) = (items[0], items[1]);
        assert!(!is_decision(note));
        assert!(is_decision(choice));
        let mut choices = BTreeMap::new();
        assert_eq!(waiting(&items, &choices, &[]), vec![choice]);
        assert_eq!(unanswered(&items, &choices), 1);
        assert_eq!(status(choice, &choices, &[]), None);
        choices.insert("capture.choice".to_owned(), false);
        assert!(waiting(&items, &choices, &[]).is_empty());
        assert_eq!(unanswered(&items, &choices), 0);
        assert_eq!(status(choice, &choices, &[]), Some(Status::Off));
        choices.insert("capture.choice".to_owned(), true);
        assert_eq!(status(choice, &choices, &[]), Some(Status::On));
        assert_eq!(status(note, &choices, &[]), None);

        let owed = ReleaseItem::Action(ActionItem {
            key: "a".into(),
            if_closed: Some("Closing skips it.".into()),
            ..Default::default()
        });
        let plain = ReleaseItem::Action(ActionItem {
            key: "p".into(),
            ..Default::default()
        });
        assert!(is_decision(&owed));
        assert!(!is_decision(&plain));
        let both = [&owed, &plain];
        assert_eq!(waiting(&both, &choices, &[]), vec![&owed]);
        let done = ["a".to_owned()];
        assert!(waiting(&both, &choices, &done).is_empty());
        assert_eq!(status(&owed, &choices, &done), Some(Status::Done));
    }

    #[test]
    fn reopening_adds_the_current_release_once() {
        let current: CurrentReply =
            decode(value_to_js(serde_json::from_str(CURRENT).unwrap())).unwrap();
        let older = release("0.1.0", "Older");
        assert_eq!(
            merge_current(&[], &current.release),
            vec![current.release.clone()]
        );
        assert_eq!(
            merge_current(std::slice::from_ref(&older), &current.release),
            vec![older.clone(), current.release.clone()]
        );
        let both = vec![older, current.release.clone()];
        assert_eq!(merge_current(&both, &current.release), both);
    }

    #[test]
    fn release_paths_keep_the_version_one_segment() {
        assert_eq!(
            release_path("0.2.0", "dismiss"),
            "/api/whats-new/0.2.0/dismiss"
        );
        assert_eq!(
            release_path("a/b c?#", "choice"),
            "/api/whats-new/a%2Fb%20c%3F%23/choice"
        );
    }

    #[test]
    fn back_returns_to_the_page_an_item_was_opened_from() {
        let from = View::Item {
            key: "k".into(),
            from: Some("0.1.0".into()),
        };
        assert_eq!(from.back(), View::Release("0.1.0".into()));
        let listed = View::Item {
            key: "k".into(),
            from: None,
        };
        assert_eq!(listed.back(), View::List);
        assert_eq!(View::Release("0.1.0".into()).back(), View::List);
        assert_eq!(View::Needs.back(), View::List);
    }

    #[test]
    fn nothing_is_drawn_without_a_release_or_while_put_off() {
        let p = prefs();
        let wn = WhatsNew::default();
        let f = draw(|| gate(&p, &wn, &noop()));
        assert_eq!(count(&f, "role", "dialog"), 0);
        let wn = shown(pending());
        wn.deferred.set(true);
        let f = draw(|| gate(&p, &wn, &noop()));
        assert_eq!(count(&f, "role", "dialog"), 0);
        wn.deferred.set(false);
        let f = draw(|| gate(&p, &wn, &noop()));
        assert_eq!(count(&f, "role", "dialog"), 1);
        assert_eq!(count(&f, "aria-modal", "true"), 1);
        assert_eq!(count(&f, "data-testid", "whatsnew-window"), 1);
    }

    #[test]
    fn the_window_lists_what_needs_you_and_what_changed() {
        let p = prefs();
        let wn = shown(pending());
        let f = draw(|| gate(&p, &wn, &noop()));
        for text in [
            "Kima 0.2.0",
            "A synthetic release for the wire fixtures.",
            "Pick anything from the list to read it.",
            "In this release",
            "Needs you",
            "What changed",
            "A synthetic choice",
            "Mixes and radio",
            "Needs you: A synthetic choice",
            "Close",
        ] {
            assert!(has(&f, text), "{text:?} in {:?}", texts(&f));
        }
        assert!(!has(&f, "Before this"));
        assert_eq!(count(&f, "data-item", "capture.choice"), 1);
        assert_eq!(count(&f, "data-item", "capture.note"), 1);
        assert_eq!(count(&f, "data-testid", "whatsnew-done"), 1);
        assert_eq!(count(&f, "data-testid", "whatsnew-waiting"), 1);

        // Answered: the tag says so, nothing waits and the button says Done.
        wn.choices
            .set(BTreeMap::from([("capture.choice".to_owned(), true)]));
        let f = draw(|| gate(&p, &wn, &noop()));
        assert!(has(&f, "On"), "{:?}", texts(&f));
        assert!(has(&f, "Done"));
        assert!(has(&f, "Press Esc to close."));
        assert_eq!(count(&f, "data-testid", "whatsnew-waiting"), 0);
    }

    #[test]
    fn an_item_page_asks_its_choice() {
        let p = prefs();
        let wn = shown(pending());
        wn.view.set(View::Item {
            key: "capture.choice".into(),
            from: None,
        });
        let f = draw(|| gate(&p, &wn, &noop()));
        for text in [
            "Synthetic text.",
            "What leaves your server: ",
            "Nothing leaves this machine.",
            "Turn it on",
            "No thanks",
            "If you don't answer, it stays off.",
            "What's new",
        ] {
            assert!(has(&f, text), "{text:?} in {:?}", texts(&f));
        }
        assert_eq!(count(&f, "aria-pressed", "false"), 2);
        assert_eq!(count(&f, "data-testid", "whatsnew-choice-on"), 1);
        assert_eq!(count(&f, "data-testid", "whatsnew-choice-off"), 1);
        assert_eq!(count(&f, "data-back", "true"), 1);
        assert_eq!(count(&f, "aria-current", "true"), 1);

        wn.choices
            .set(BTreeMap::from([("capture.choice".to_owned(), false)]));
        let f = draw(|| gate(&p, &wn, &noop()));
        assert_eq!(count(&f, "aria-pressed", "true"), 1);
        assert_eq!(
            attr(&f, "whatsnew-choice-off", "aria-pressed").as_deref(),
            Some("true")
        );
        assert!(!has(&f, "If you don't answer, it stays off."));
    }

    #[test]
    fn older_unread_releases_are_listed_with_the_full_history_link() {
        let p = prefs();
        let mut releases = vec![release("0.1.0", "Older")];
        releases.extend(pending());
        let wn = shown(releases);
        let f = draw(|| gate(&p, &wn, &noop()));
        assert!(has(&f, "Before this"));
        assert!(has(&f, "Older"));
        assert_eq!(count(&f, "data-release", "0.1.0"), 1);
        assert_eq!(count(&f, "href", "/changelog"), 1);
        assert!(has(
            &f,
            "The full history lives at /changelog, newest first."
        ));
        // The newest is the heading.
        assert!(has(&f, "Kima 0.2.0"));

        wn.view.set(View::Release("0.1.0".into()));
        let f = draw(|| gate(&p, &wn, &noop()));
        assert!(has(&f, "Older note"), "{:?}", texts(&f));
        assert_eq!(count(&f, "data-item", "0.1.0.note"), 1);
    }

    #[test]
    fn server_text_stays_text_and_only_safe_links_are_kept() {
        let p = prefs();
        let mut releases = pending();
        let r = &mut releases[0];
        r.title = "<script>alert(1)</script>".into();
        r.note = Some(ReleaseNote {
            from: "<b>Dimmu</b>".into(),
            body: "Hi <img src=x onerror=alert(1)>\n\n- one\n- <i>two</i>".into(),
        });
        if let ReleaseItem::Note(n) = &mut r.items[0] {
            n.links = Some(vec![
                ReleaseLink {
                    label: "Settings".into(),
                    href: "/settings".into(),
                },
                ReleaseLink {
                    label: "Notes".into(),
                    href: "https://example.org/n".into(),
                },
                ReleaseLink {
                    label: "Evil".into(),
                    href: "javascript:alert(1)".into(),
                },
                ReleaseLink {
                    label: "Elsewhere".into(),
                    href: "//evil.example".into(),
                },
            ]);
        }
        let wn = shown(releases);
        let f = draw(|| gate(&p, &wn, &noop()));
        for literal in [
            "<script>alert(1)</script>",
            "Hi <img src=x onerror=alert(1)>",
            "<i>two</i>",
            "A note from <b>Dimmu</b>",
        ] {
            assert!(has(&f, literal), "{literal:?} in {:?}", texts(&f));
        }
        wn.view.set(View::Item {
            key: "capture.note".into(),
            from: None,
        });
        let f = draw(|| gate(&p, &wn, &noop()));
        let names = tags(&f);
        for bad in ["script", "img", "b", "i"] {
            assert!(!names.iter().any(|n| n == bad), "<{bad}> in {names:?}");
        }
        assert_eq!(count(&f, "data-testid", "whatsnew-link"), 2);
        assert_eq!(count(&f, "href", "/settings"), 1);
        assert_eq!(count(&f, "href", "https://example.org/n"), 1);
        assert_eq!(count(&f, "target", "_blank"), 1);
        assert!(!f.map.values().any(|n| {
            n.attrs
                .values()
                .any(|v| v.contains("javascript") || v.contains("evil"))
        }));
    }

    #[test]
    fn closing_says_saving_and_a_failed_close_says_so() {
        let p = prefs();
        let wn = shown(pending());
        wn.closing.set(true);
        let f = draw(|| gate(&p, &wn, &noop()));
        assert!(has(&f, "Saving…"));
        assert_eq!(
            attr(&f, "whatsnew-done", "disabled").as_deref(),
            Some("true")
        );
        wn.closing.set(false);
        wn.close_failed.set(true);
        let f = draw(|| gate(&p, &wn, &noop()));
        assert!(has(&f, "Couldn't save. Try again."));
        assert_eq!(count(&f, "data-testid", "whatsnew-close-error"), 1);
        assert_eq!(count(&f, "role", "alert"), 1);
    }

    #[test]
    fn the_chip_shows_the_version_open_count_and_update() {
        let p = prefs();
        let wn = WhatsNew::default();
        let f = draw(|| chip(&p, &wn, Rc::new(|| {})));
        assert!(has(&f, &format!("v{VERSION}")));
        assert_eq!(
            attr(&f, "version-chip", "aria-label"),
            Some(format!("What's new in v{VERSION}"))
        );
        assert_eq!(
            attr(&f, "version-chip", "title"),
            Some(format!("What's new in v{VERSION}"))
        );
        assert_eq!(count(&f, "data-testid", "version-chip-update"), 0);
        assert_eq!(count(&f, "data-testid", "version-chip-open"), 0);

        wn.open_count.set(2);
        wn.update.set(Some("9.9.9".into()));
        let f = draw(|| chip(&p, &wn, Rc::new(|| {})));
        assert!(has(&f, "· 2 open"), "{:?}", texts(&f));
        assert_eq!(count(&f, "data-testid", "version-chip-update"), 1);
        assert_eq!(
            attr(&f, "version-chip", "aria-label"),
            Some(format!(
                "What's new in v{VERSION} — update available: v9.9.9 — 2 open"
            ))
        );
        assert_eq!(
            attr(&f, "version-chip", "title"),
            Some("Update available: v9.9.9".to_owned())
        );
        assert_eq!(count(&f, "type", "button"), 1);
    }

    #[test]
    fn the_phone_menu_entry_follows_the_language() {
        let p = prefs();
        p.set_locale(Locale::Pl);
        let wn = WhatsNew::default();
        wn.open_count.set(3);
        let f = draw(|| menu_entry(&p, &wn, Rc::new(|| {})));
        assert!(
            has(&f, &format!("Co nowego w v{VERSION}")),
            "{:?}",
            texts(&f)
        );
        assert!(has(&f, "· 3 otwarte"), "{:?}", texts(&f));
        assert_eq!(count(&f, "data-testid", "drawer-whats-new"), 1);
        assert_eq!(count(&f, "href", "/changelog"), 0);
    }

    #[test]
    fn the_page_behind_is_inert_only_while_the_window_shows() {
        let wn = WhatsNew::default();
        assert!(!transaction(|c| wn.is_shown().get(c)));
        let wn = shown(pending());
        assert!(transaction(|c| wn.is_shown().get(c)));
        wn.deferred.set(true);
        assert!(!transaction(|c| wn.is_shown().get(c)));
    }

    #[test]
    fn escape_closes_the_list_and_steps_back_from_a_page() {
        assert_eq!(escape(&View::List), None);
        assert_eq!(escape(&View::Needs), Some(View::List));
        assert_eq!(escape(&View::Release("0.1.0".into())), Some(View::List));
        assert_eq!(
            escape(&View::Item {
                key: "k".into(),
                from: Some("0.1.0".into())
            }),
            Some(View::Release("0.1.0".into()))
        );
    }

    #[test]
    fn tab_wraps_inside_the_window() {
        let p = prefs();
        let wn = shown(pending());
        let f = draw(|| gate(&p, &wn, &noop()));
        assert_eq!(count(&f, "data-focus-edge", "start"), 1);
        assert_eq!(count(&f, "data-focus-edge", "end"), 1);
        assert_eq!(count(&f, "tabindex", "0"), 2);
    }
}
