//! `/soulseek`: search other Soulseek users' shared files through the server's slskd and download
//! one audio file at a time into the library (M7 Task 5b, D-304).
//!
//! Only the administrator's main profile sees the controls, and only while the server reports the
//! narrow `canAcquireSoulseek` capability (the general `canAcquire` stays false). Nothing is
//! requested from the Soulseek routes for anyone else.
//!
//! D-306: search is offered only while the server's slskd reports it is connected *and* signed in
//! to the Soulseek network; otherwise the page says so and points to Settings, instead of letting a
//! search fail. The downloads list is shown either way.
//!
//! Bounded and fenced: one search at a time (a new one discards the old session on the server),
//! polls stop after a fixed budget, every answer is checked against the page instance and the
//! search generation before it is shown, and leaving the page discards the current search. An
//! enqueue is sent once; a missing answer is reported as an unknown outcome and the list is
//! re-read, never re-posted. The list is the server's stored state, not page memory.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Resource, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::client::load;
use crate::api::soulseek::{self as api, Download, Hit, Phase, Readiness};
use crate::api::soulseek_network::{self as network, Network};
use crate::i18n::{self, Msg, UiError};
use crate::route::Route;
use crate::ui::{BTN_PRIMARY, Ctx, INPUT, LABEL, error_row, fixed_text, flag, loading_row};

/// How often a running search is read, and for how long (the server ends a search after 10 s).
const SEARCH_POLL_MS: u32 = 1000;
const SEARCH_POLLS: u32 = 30;
/// How often the list is re-read while a request is still moving, and how many times.
const LIST_POLL_MS: u32 = 3000;
const LIST_POLLS: u32 = 200;
/// Result rows listed at most.
const SHOWN: usize = 100;
// Every loop ends: at most a minute of search polling and fifteen minutes of list refreshing.
const _: () = assert!(SEARCH_POLLS * SEARCH_POLL_MS <= 60_000);
const _: () = assert!(LIST_POLLS * LIST_POLL_MS <= 15 * 60_000);

const BUTTON: &str = "inline-flex items-center justify-center rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:border-brand disabled:opacity-50 disabled:cursor-not-allowed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchState {
    Idle,
    Searching,
    Done,
    /// The poll budget ran out before the server said complete.
    Stopped,
    /// The server no longer has the session (expired or discarded).
    Gone,
}

/// One page instance. Clones share everything.
#[derive(Clone)]
struct Page {
    ctx: Ctx,
    /// Cleared when the page is removed: late answers are dropped.
    alive: Rc<Cell<bool>>,
    query: Value<String>,
    search_gen: Rc<Cell<u64>>,
    search_id: Rc<RefCell<Option<String>>>,
    starting: Value<bool>,
    search: Value<SearchState>,
    hits: Value<Rc<Vec<Hit>>>,
    search_error: Value<Option<UiError>>,
    chosen: Value<Option<Hit>>,
    artist: Value<String>,
    album: Value<String>,
    posting: Value<bool>,
    form_error: Value<Option<UiError>>,
    notice: Value<Option<Msg>>,
    list: Value<Option<Rc<Vec<Download>>>>,
    download_tab: Value<api::DownloadTab>,
    list_error: Value<Option<String>>,
    list_gen: Rc<Cell<u64>>,
    follow_stopped: Value<bool>,
    acting: Value<bool>,
    action_error: Value<Option<UiError>>,
    action_done: Value<Option<Msg>>,
}

/// Whether the page's controls exist for this account: admin role AND the main profile.
fn allowed(me: &Resource<Rc<MeResponse>>) -> Option<bool> {
    match me {
        Resource::Ready(me) => Some(crate::auth::is_admin(me)),
        _ => None,
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let me = ctx.me();
    let body = me.render_value(bind!(ctx, |state: Resource<Rc<MeResponse>>| {
        match (allowed(&state), state) {
            (Some(true), _) => admin(&ctx),
            (Some(false), _) => {
                dom! { <p role="status" class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::SoulseekAdminOnly)}</p> }
            }
            (None, Resource::Error(message)) => error_row(message),
            (None, _) => loading_row(&ctx.prefs),
        }
    }));
    dom! {
        <div class="page-shell py-8 space-y-6" data-testid="soulseek-page">
            <div class="space-y-2">
                <h1 class="text-2xl font-semibold tracking-tight">{ctx.prefs.text(Msg::SoulseekTitle)}</h1>
                <p class="text-sm text-[var(--text-secondary)] max-w-3xl">{ctx.prefs.text(Msg::SoulseekPageIntro)}</p>
            </div>
            {body}
        </div>
    }
}

/// The search page's Soulseek panel (D-420): searches for `q` at once. Its downloads are listed on
/// `/soulseek`.
pub fn render_search(ctx: &Ctx, q: &str) -> DomNode {
    let page = Page::new(ctx, q.to_owned());
    let search = when_ready(&page, |page| {
        if get_driver().is_browser() {
            // Writes are not allowed while rendering: start the search afterwards.
            get_driver().spawn(bind!(page, async move { page.start_search() }));
        }
        search_section(page, true)
    });
    let root = DomElement::new("div").attr_static("class", "space-y-4");
    root.append_drop_resource(DropResource::new(bind!(page, || page.retire())));
    root.child(search)
        .child(dom! {
            <a class="inline-flex min-h-11 items-center text-sm text-brand hover:underline" href={Route::Soulseek.to_string()}>{ctx.prefs.text(Msg::SearchSoulseekDownloads)}</a>
        })
        .into()
}

/// `view` once the server's slskd is signed in to the network; otherwise what is missing.
fn when_ready(page: &Page, view: fn(&Page) -> DomNode) -> DomNode {
    let ctx = &page.ctx;
    let readiness = load(bind!(ctx, async move { api::readiness(&ctx.client).await }));
    readiness.render_value(bind!(page, |state: Resource<Rc<Readiness>>| {
        match state {
            Resource::Ready(r) => match r.as_ref() {
                Readiness::Ready => view(&page),
                Readiness::Unavailable => unavailable(&page.ctx),
                Readiness::Offline(net) => offline(&page.ctx, net),
            },
            Resource::Error(message) => error_row(message),
            Resource::Loading => loading_row(&page.ctx.prefs),
        }
    }))
}

/// The admin's page: the capability decides whether search exists; the list is always shown.
fn admin(ctx: &Ctx) -> DomNode {
    // The top bar's text carries over.
    let page = Page::new(ctx, transaction(|c| ctx.query.get(c)));
    let search = when_ready(&page, |page| search_section(page, false));
    let root = DomElement::new("div").attr_static("class", "space-y-8");
    root.append_drop_resource(DropResource::new(bind!(page, || page.retire())));
    if get_driver().is_browser() {
        // Writes are not allowed while rendering: start the first read afterwards.
        get_driver().spawn(bind!(page, async move { page.reload_list() }));
    }
    root.child(downloads_section(&page)).child(search).into()
}

fn unavailable(ctx: &Ctx) -> DomNode {
    let href = format!("{}#soulseek", Route::Settings);
    dom! {
        <div role="status" class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-2 max-w-3xl" data-soulseek="unavailable">
            <p class="text-sm text-white">{ctx.prefs.text(Msg::SoulseekUnavailable)}</p>
            <a class="text-sm text-brand hover:underline" href={href}>{ctx.prefs.text(Msg::SoulseekOpenSettings)}</a>
        </div>
    }
}

/// slskd is set up but not signed in to the Soulseek network (or did not answer): no search box.
fn offline(ctx: &Ctx, net: &Network) -> DomNode {
    let href = format!("{}#soulseek", Route::Settings);
    let reason = net
        .problem
        .as_deref()
        .and_then(network::problem_msg)
        .or_else(|| net.state.as_deref().and_then(network::state_msg))
        .unwrap_or(Msg::NetworkUnknownState);
    dom! {
        <div role="status" class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-2 max-w-3xl" data-soulseek="offline">
            <p class="text-sm text-white">{ctx.prefs.text(Msg::SoulseekNetworkOffline)}</p>
            <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(reason)}</p>
            <a class="text-sm text-brand hover:underline" href={href}>{ctx.prefs.text(Msg::SoulseekConnectInSettings)}</a>
        </div>
    }
}

/// A message that follows the language; server text stays as received.
fn note(ctx: &Ctx, value: Value<Option<UiError>>, class: &'static str) -> DomNode {
    let locale = ctx.prefs.locale.clone();
    Computed::from(move |c| value.get(c).map(|e| e.text(locale.get(c)))).render_value(move |text| {
        match text {
            Some(text) => dom! { <p role="alert" class={class}>{text}</p> },
            None => dom! { <span class="hidden" /> },
        }
    })
}

fn done_note(ctx: &Ctx, value: Value<Option<Msg>>) -> DomNode {
    let locale = ctx.prefs.locale.clone();
    Computed::from(move |c| value.get(c).map(|m| m.text(locale.get(c)).to_owned())).render_value(
        |text| match text {
            Some(text) => dom! { <p role="status" class="text-sm text-success">{text}</p> },
            None => dom! { <span class="hidden" /> },
        },
    )
}

impl Page {
    fn new(ctx: &Ctx, query: String) -> Self {
        Page {
            ctx: ctx.clone(),
            alive: Rc::new(Cell::new(true)),
            query: Value::new(query),
            search_gen: Rc::new(Cell::new(0)),
            search_id: Rc::new(RefCell::new(None)),
            starting: Value::new(false),
            search: Value::new(SearchState::Idle),
            hits: Value::new(Rc::new(Vec::new())),
            search_error: Value::new(None),
            chosen: Value::new(None),
            artist: Value::new(String::new()),
            album: Value::new(String::new()),
            posting: Value::new(false),
            form_error: Value::new(None),
            notice: Value::new(None),
            list: Value::new(None),
            download_tab: Value::new(api::DownloadTab::Active),
            list_error: Value::new(None),
            list_gen: Rc::new(Cell::new(0)),
            follow_stopped: Value::new(false),
            acting: Value::new(false),
            action_error: Value::new(None),
            action_done: Value::new(None),
        }
    }

    /// The page is gone: stop every loop and discard the current search (writes are not allowed
    /// here, so only plain cells change).
    fn retire(&self) {
        self.alive.set(false);
        self.search_gen.set(self.search_gen.get() + 1);
        self.list_gen.set(self.list_gen.get() + 1);
        self.discard_current();
    }

    fn is_current(&self, generation: u64) -> bool {
        self.alive.get() && self.search_gen.get() == generation
    }

    /// Best effort: the server also expires a search after five minutes.
    fn discard_current(&self) {
        if let Some(id) = self.search_id.borrow_mut().take() {
            let client = self.ctx.client.clone();
            get_driver().spawn(async move {
                let _ = api::discard(&client, &id).await;
            });
        }
    }

    fn start_search(&self) {
        if transaction(|c| self.starting.get(c)) {
            return;
        }
        let typed = transaction(|c| self.query.get(c));
        let body = match api::search_body(&typed) {
            Ok(body) => body,
            Err(message) => {
                self.search_error.set(Some(UiError::Msg(message)));
                return;
            }
        };
        let generation = self.search_gen.get() + 1;
        self.search_gen.set(generation);
        self.discard_current();
        self.starting.set(true);
        self.search_error.set(None);
        self.notice.set(None);
        self.chosen.set(None);
        self.hits.set(Rc::new(Vec::new()));
        self.search.set(SearchState::Searching);
        let page = self.clone();
        get_driver().spawn(async move {
            let started = api::start(&page.ctx.client, &body).await;
            if !page.alive.get() {
                if let Ok(id) = started {
                    let _ = api::discard(&page.ctx.client, &id).await;
                }
                return;
            }
            page.starting.set(false);
            let id = match started {
                Ok(id) if page.is_current(generation) => id,
                Ok(id) => {
                    let _ = api::discard(&page.ctx.client, &id).await;
                    return;
                }
                Err(err) => {
                    if page.is_current(generation) {
                        page.search.set(SearchState::Idle);
                        page.search_error.set(Some(UiError::Server(err.message)));
                    }
                    return;
                }
            };
            *page.search_id.borrow_mut() = Some(id.clone());
            page.follow_search(generation, id).await;
        });
    }

    async fn follow_search(&self, generation: u64, id: String) {
        for _ in 0..SEARCH_POLLS {
            get_driver().sleep(SEARCH_POLL_MS).await;
            if !self.is_current(generation) {
                return;
            }
            let answer = api::results(&self.ctx.client, &id).await;
            if !self.is_current(generation) {
                return;
            }
            match answer {
                Ok(results) => {
                    let complete = results.complete;
                    self.hits.set(Rc::new(results.results));
                    if complete {
                        self.search.set(SearchState::Done);
                        return;
                    }
                }
                Err(err) if err.status == Some(404) => {
                    self.search_id.borrow_mut().take();
                    self.search.set(SearchState::Gone);
                    return;
                }
                // A failed read is retried by the next poll; the budget still bounds it.
                Err(_) => {}
            }
        }
        if self.is_current(generation) {
            self.search.set(SearchState::Stopped);
        }
    }

    fn choose(&self, hit: &Hit) {
        self.artist
            .set(api::suggestion(hit.parsed_artist.as_deref()));
        self.album.set(api::suggestion(hit.parsed_album.as_deref()));
        self.form_error.set(None);
        self.notice.set(None);
        self.chosen.set(Some(hit.clone()));
    }

    /// Sends the request once; never repeated by the page.
    fn download(&self) {
        if transaction(|c| self.posting.get(c)) {
            return;
        }
        let Some(hit) = transaction(|c| self.chosen.get(c)) else {
            return;
        };
        let (artist, album) = transaction(|c| (self.artist.get(c), self.album.get(c)));
        let body = match api::download_body(&hit, &artist, &album) {
            Ok(body) => body,
            Err(message) => {
                self.form_error.set(Some(UiError::Msg(message)));
                return;
            }
        };
        self.posting.set(true);
        self.form_error.set(None);
        let page = self.clone();
        get_driver().spawn(async move {
            let answer = api::enqueue(&page.ctx.client, &body).await;
            if !page.alive.get() {
                return;
            }
            page.posting.set(false);
            match answer {
                Ok(_) => {
                    page.download_tab.set(api::DownloadTab::Active);
                    page.chosen.set(None);
                    page.notice.set(Some(Msg::SoulseekQueued));
                }
                Err(err) => page.form_error.set(Some(match api::enqueue_failure(&err) {
                    Ok(server) => UiError::Server(server),
                    Err(unknown) => UiError::Msg(unknown),
                })),
            }
            page.reload_list();
        });
    }

    /// Reads the list now and keeps re-reading it while a request is still moving (bounded). A
    /// newer reload supersedes this one.
    fn reload_list(&self) {
        let generation = self.list_gen.get() + 1;
        self.list_gen.set(generation);
        self.follow_stopped.set(false);
        let page = self.clone();
        get_driver().spawn(async move {
            let current = || page.alive.get() && page.list_gen.get() == generation;
            for round in 1..=LIST_POLLS {
                let answer = api::recent(&page.ctx.client).await;
                if !current() {
                    return;
                }
                let moving = match answer {
                    Ok(rows) => {
                        page.list_error.set(None);
                        let moving = rows.iter().any(|d| api::phase(&d.state) == Phase::Active);
                        page.list.set(Some(Rc::new(rows)));
                        moving
                    }
                    Err(err) => {
                        page.list_error.set(Some(err.message));
                        true
                    }
                };
                if !moving {
                    return;
                }
                if round == LIST_POLLS {
                    page.follow_stopped.set(true);
                    return;
                }
                get_driver().sleep(LIST_POLL_MS).await;
                if !current() {
                    return;
                }
            }
        });
    }

    /// Cancel (`settle == None`) or settle a request waiting for a person; one action at a time.
    fn act(&self, id: String, settle: Option<bool>) {
        if transaction(|c| self.acting.get(c)) || !api::is_id(&id) {
            return;
        }
        self.acting.set(true);
        self.action_error.set(None);
        self.action_done.set(None);
        let page = self.clone();
        get_driver().spawn(async move {
            let client = &page.ctx.client;
            let answer = match settle {
                None => api::cancel(client, &id).await.map(|outcome| match outcome {
                    api::Cancelled::Done => Msg::SoulseekCancelledNow,
                    api::Cancelled::Requested => Msg::SoulseekCancelPending,
                }),
                Some(cancelled) => api::reconcile(client, &id, cancelled)
                    .await
                    .map(|()| Msg::SoulseekSettled),
            };
            if !page.alive.get() {
                return;
            }
            page.acting.set(false);
            match answer {
                Ok(done) => page.action_done.set(Some(done)),
                Err(err) => page.action_error.set(Some(UiError::Server(err.message))),
            }
            page.reload_list();
        });
    }
}

/// `panel`: inside the search page, which has its own heading.
fn search_section(page: &Page, panel: bool) -> DomNode {
    let ctx = &page.ctx;
    let submit = bind!(page, || page.start_search());
    let state = page.search.to_computed();
    let status = {
        let locale = ctx.prefs.locale.clone();
        let state = state.clone();
        Computed::from(move |c| {
            let msg = match state.get(c) {
                SearchState::Idle => return None,
                SearchState::Searching => Msg::SoulseekSearching,
                SearchState::Done => Msg::SoulseekSearchDone,
                SearchState::Stopped => Msg::SoulseekSearchStopped,
                SearchState::Gone => Msg::SoulseekSearchExpired,
            };
            Some(msg.text(locale.get(c)).to_owned())
        })
    }
    .render_value(|text| match text {
        Some(text) => {
            dom! { <p role="status" class="text-sm text-[var(--text-secondary)]" data-soulseek="search-state">{text}</p> }
        }
        None => dom! { <span class="hidden" /> },
    });
    let results = {
        let (hits, state) = (page.hits.to_computed(), state.clone());
        Computed::from(move |c| (hits.get(c), state.get(c)))
    }
    .render_value(bind!(page, |(hits, state): (Rc<Vec<Hit>>, SearchState)| {
        results_view(&page, &hits, state)
    }));
    // The page's own field already asks for the panel.
    let intro = if panel {
        dom! { <span class="hidden" /> }
    } else {
        dom! {
            <div class="space-y-4">
                <h2 class="text-lg font-bold text-white">{ctx.prefs.text(Msg::SoulseekQueryLabel)}</h2>
                <p class="text-xs text-[var(--text-muted)] max-w-3xl">{ctx.prefs.text(Msg::SoulseekLimitations)}</p>
            <form class="flex flex-col sm:flex-row gap-2 max-w-3xl" on_submit={submit} data-soulseek="search-form">
                <input id="soulseek-query" type="search" name="soulseek-query" autocomplete="off" spellcheck="false"
                    aria-label={ctx.prefs.text(Msg::SoulseekQueryLabel)} placeholder={ctx.prefs.text(Msg::SoulseekQueryPlaceholder)}
                    class={INPUT} value={page.query.to_computed()}
                    on_input={bind!(page, |v: String| page.query.set(v))} />
                <button type="submit" class={BTN_PRIMARY} disabled={flag(page.starting.to_computed())}>{ctx.prefs.text(Msg::SoulseekSearchButton)}</button>
            </form>
            </div>
        }
    };
    dom! {
        <section class="space-y-4" aria-label={ctx.prefs.text(Msg::SoulseekQueryLabel)}>
            {intro}
            {note(ctx, page.search_error.clone(), "text-sm text-danger-light")}
            {status}
            {done_note(ctx, page.notice.clone())}
            {results}
        </section>
    }
}

fn results_view(page: &Page, hits: &[Hit], state: SearchState) -> DomNode {
    let ctx = &page.ctx;
    if hits.is_empty() {
        return if matches!(state, SearchState::Done | SearchState::Stopped) {
            dom! { <p class="text-sm text-[var(--text-muted)]" data-soulseek="no-results">{ctx.prefs.text(Msg::SoulseekNoResults)}</p> }
        } else {
            dom! { <span class="hidden" /> }
        };
    }
    let (total, shown) = (hits.len(), hits.len().min(SHOWN));
    let count = ctx
        .prefs
        .format(move |l| i18n::soulseek_results(l, total, shown));
    let rows: Vec<DomNode> = hits
        .iter()
        .take(SHOWN)
        .map(|hit| result_row(page, hit))
        .collect();
    dom! {
        <div class="space-y-2">
            <p class="text-xs text-[var(--text-muted)]" data-soulseek="result-count">{count}</p>
            <ul class="divide-y divide-white/5 rounded-lg border border-white/10" data-soulseek="results">{..rows}</ul>
        </div>
    }
}

fn result_row(page: &Page, hit: &Hit) -> DomNode {
    let ctx = &page.ctx;
    let (size, bitrate) = (hit.size, hit.bitrate);
    let details = ctx.prefs.format(move |l| {
        let mut parts = vec![i18n::file_size(l, size)];
        if bitrate > 0 {
            parts.push(i18n::bitrate(l, bitrate));
        }
        parts.join(" · ")
    });
    let picked = hit.clone();
    let choose = bind!(page, picked, |_| page.choose(&picked));
    let (filename, path, peer, format) = (
        hit.filename.clone(),
        hit.path.clone(),
        hit.username.clone(),
        hit.format.to_uppercase(),
    );
    // The form opens under its row: above the list it was off a phone's screen.
    let own = hit.clone();
    let form = page
        .chosen
        .map(move |chosen| chosen.filter(|c| *c == own))
        .render_value(bind!(page, |chosen: Option<Hit>| match chosen {
            Some(hit) => download_form(&page, hit),
            None => dom! { <span class="hidden" /> },
        }));
    dom! {
        <li class="p-3 space-y-3" data-soulseek="result">
            <div class="flex items-center justify-between gap-3">
            <div class="min-w-0 space-y-0.5">
                <p class="text-sm font-medium text-white break-words">{filename}</p>
                <p class="text-xs text-[var(--text-muted)] truncate" title={path.clone()}>{path}</p>
                <p class="text-xs text-[var(--text-secondary)]">
                    <span>{format}</span>{" · "}<span>{details}</span>{" · "}
                    <span>{ctx.prefs.text(Msg::SoulseekSharedBy)}</span>{" "}<span class="break-words">{peer}</span>
                </p>
            </div>
            <button type="button" class={format!("{BUTTON} shrink-0")} on_click={choose}>{ctx.prefs.text(Msg::SoulseekChoose)}</button>
            </div>
            {form}
        </li>
    }
}

fn download_form(page: &Page, hit: Hit) -> DomNode {
    let ctx = &page.ctx;
    let check = {
        let (artist, album, hit, locale) = (
            page.artist.clone(),
            page.album.clone(),
            hit.clone(),
            ctx.prefs.locale.clone(),
        );
        Computed::from(move |c| {
            let (artist, album) = (artist.get(c), album.get(c));
            match api::download_body(&hit, &artist, &album) {
                Ok(_) => Ok(api::destination(&hit, &artist, &album)),
                Err(why) => Err(why.text(locale.get(c)).to_owned()),
            }
        })
    };
    let preview = check.render_value(|check| match check {
        Ok(destination) => dom! {
            <p class="text-sm text-white break-all" data-soulseek="destination">{destination}</p>
        },
        Err(why) => dom! {
            <p role="status" class="text-sm text-warning" data-soulseek="invalid">{why}</p>
        },
    });
    let blocked = {
        let (check, posting) = (check.clone(), page.posting.to_computed());
        Computed::from(move |c| posting.get(c) || check.get(c).is_err())
    };
    let submit = bind!(page, || page.download());
    let close = bind!(page, |_| page.chosen.set(None));
    let size = hit.size;
    let details = ctx.prefs.format(move |l| i18n::file_size(l, size));
    let (filename, peer) = (hit.filename.clone(), hit.username.clone());
    dom! {
        <form class="rounded-lg border border-brand/30 bg-white/5 p-4 space-y-3 max-w-3xl" on_submit={submit} data-soulseek="download-form">
            <h3 class="text-base font-semibold text-white">{ctx.prefs.text(Msg::SoulseekDownloadHeading)}</h3>
            <p class="text-sm text-white break-all">{filename}</p>
            <p class="text-xs text-[var(--text-secondary)]"><span>{details}</span>{" · "}<span>{ctx.prefs.text(Msg::SoulseekSharedBy)}</span>{" "}<span class="break-all">{peer}</span></p>
            <div class="grid gap-3 sm:grid-cols-2">
                <label class="block">
                    <span class={LABEL}>{ctx.prefs.text(Msg::SoulseekArtistLabel)}</span>
                    <input id="soulseek-artist" type="text" name="soulseek-artist" autocomplete="off" spellcheck="false" class={INPUT}
                        value={page.artist.to_computed()} on_input={bind!(page, |v: String| page.artist.set(v))}
                        disabled={flag(page.posting.to_computed())} />
                </label>
                <label class="block">
                    <span class={LABEL}>{ctx.prefs.text(Msg::SoulseekAlbumLabel)}</span>
                    <input id="soulseek-album" type="text" name="soulseek-album" autocomplete="off" spellcheck="false" class={INPUT}
                        value={page.album.to_computed()} on_input={bind!(page, |v: String| page.album.set(v))}
                        disabled={flag(page.posting.to_computed())} />
                </label>
            </div>
            <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::SoulseekSuggestedNote)}</p>
            <div class="space-y-1">
                <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::SoulseekDestinationLabel)}</p>
                {preview}
            </div>
            {note(ctx, page.form_error.clone(), "text-sm text-danger-light")}
            <div class="flex flex-wrap gap-2">
                <button type="submit" class={BTN_PRIMARY} disabled={flag(blocked)}>{ctx.prefs.text(Msg::SoulseekDownloadButton)}</button>
                <button type="button" class={BUTTON} on_click={close} disabled={flag(page.posting.to_computed())}>{ctx.prefs.text(Msg::SoulseekCloseChoice)}</button>
            </div>
        </form>
    }
}

fn downloads_section(page: &Page) -> DomNode {
    let ctx = &page.ctx;
    let refresh = bind!(page, |_| page.reload_list());
    let selected = {
        let (list, tab) = (page.list.clone(), page.download_tab.clone());
        Computed::from(move |c| {
            list.get(c).map(|rows| {
                Rc::new(
                    rows.iter()
                        .filter(|d| tab.get(c).includes(&d.state))
                        .cloned()
                        .collect::<Vec<_>>(),
                )
            })
        })
    };
    let list = selected.render_value(bind!(page, |rows: Option<Rc<Vec<Download>>>| match rows {
            None => loading_row(&page.ctx.prefs),
            Some(rows) if rows.is_empty() => {
                let tab = page.download_tab.to_computed();
                let ctx = page.ctx.clone();
                tab.render_value(move |tab| {
                    let msg = match tab {
                        api::DownloadTab::Active => Msg::SoulseekActiveEmpty,
                        api::DownloadTab::History => Msg::SoulseekHistoryEmpty,
                    };
                    dom! { <p class="text-sm text-[var(--text-muted)]" data-soulseek="downloads-empty">{ctx.prefs.text(msg)}</p> }
                })
            },
            Some(rows) => {
                let items: Vec<DomNode> = rows.iter().map(|d| download_row(&page, d)).collect();
                dom! { <ul class="divide-y divide-white/5 rounded-lg border border-white/10" data-soulseek="downloads">{..items}</ul> }
            }
        }));
    let list_error = page.list_error.render_value(|error| match error {
        Some(message) => dom! { <p role="alert" class="text-sm text-danger-light">{message}</p> },
        None => dom! { <span class="hidden" /> },
    });
    let stopped = page
        .follow_stopped
        .render_value(bind!(page, |stopped: bool| if stopped {
            dom! { <p role="status" class="text-xs text-warning">{page.ctx.prefs.text(Msg::SoulseekFollowStopped)}</p> }
        } else {
            dom! { <span class="hidden" /> }
        }));
    dom! {
        <section class="space-y-3" aria-labelledby="soulseek-downloads-heading">
            <div class="flex items-center justify-between gap-3 max-w-3xl">
                <h2 id="soulseek-downloads-heading" class="text-lg font-bold text-white">{ctx.prefs.text(Msg::SoulseekDownloadsHeading)}</h2>
                <button type="button" class={BUTTON} on_click={refresh} name="soulseek-refresh">{ctx.prefs.text(Msg::Refresh)}</button>
            </div>
            <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::SoulseekDownloadsNote)}</p>
            <div class="flex flex-wrap gap-2" role="group" aria-label={ctx.prefs.text(Msg::SoulseekDownloadsHeading)}>
                <button type="button" id="soulseek-downloads-active" class={BUTTON}
                    aria-pressed={flag(page.download_tab.map(|t| t == api::DownloadTab::Active))}
                    on_click={bind!(page, |_| page.download_tab.set(api::DownloadTab::Active))}>{ctx.prefs.text(Msg::SoulseekActiveTab)}</button>
                <button type="button" id="soulseek-downloads-history" class={BUTTON}
                    aria-pressed={flag(page.download_tab.map(|t| t == api::DownloadTab::History))}
                    on_click={bind!(page, |_| page.download_tab.set(api::DownloadTab::History))}>{ctx.prefs.text(Msg::SoulseekHistoryTab)}</button>
            </div>
            {note(ctx, page.action_error.clone(), "text-sm text-danger-light")}
            {done_note(ctx, page.action_done.clone())}
            {list_error}
            {stopped}
            <div class="max-w-3xl">{list}</div>
        </section>
    }
}

fn download_row(page: &Page, d: &Download) -> DomNode {
    let ctx = &page.ctx;
    let state = match api::state_label(&d.state) {
        Some(msg) => ctx.prefs.text(msg),
        None => fixed_text(d.state.clone()),
    };
    let size = d.expected_size;
    let details = ctx.prefs.format(move |l| i18n::file_size(l, size));
    let reason = match d.failure_reason.as_deref() {
        Some(code) => {
            let text = match api::failure_label(code) {
                Some(msg) => ctx.prefs.text(msg),
                None => fixed_text(code.to_owned()),
            };
            dom! { <p class="text-xs text-danger-light"><span>{ctx.prefs.text(Msg::SoulseekReasonLabel)}</span>{": "}<span>{text}</span></p> }
        }
        None => dom! { <span class="hidden" /> },
    };
    let pending = if d.cancel_requested && api::phase(&d.state) != Phase::Finished {
        dom! { <p class="text-xs text-warning">{ctx.prefs.text(Msg::SoulseekCancelPending)}</p> }
    } else {
        dom! { <span class="hidden" /> }
    };
    let busy = page.acting.to_computed();
    let actions = if api::phase(&d.state) == Phase::NeedsPerson {
        // A code the page cannot explain further is shown as received.
        let code = d.reconcile_reason.clone().unwrap_or_default();
        let id = d.id.clone();
        let fail = bind!(page, id, |_| page.act(id.clone(), Some(false)));
        let cancel = bind!(page, id, |_| page.act(id.clone(), Some(true)));
        dom! {
            <div class="space-y-2" data-soulseek="needs-person">
                <p class="text-xs text-warning">{ctx.prefs.text(Msg::SoulseekNeedsPersonHelp)}</p>
                <p class="text-xs text-[var(--text-muted)]">{code}</p>
                <div class="flex flex-wrap gap-2">
                    <button type="button" class={BUTTON} on_click={fail} disabled={flag(busy.clone())}>{ctx.prefs.text(Msg::SoulseekMarkFailed)}</button>
                    <button type="button" class={BUTTON} on_click={cancel} disabled={flag(busy)}>{ctx.prefs.text(Msg::SoulseekMarkCancelled)}</button>
                </div>
            </div>
        }
    } else if api::cancellable(d) {
        let id = d.id.clone();
        let cancel = bind!(page, id, |_| page.act(id.clone(), None));
        dom! {
            <button type="button" class={BUTTON} on_click={cancel} disabled={flag(busy)} data-soulseek="cancel">{ctx.prefs.text(Msg::SoulseekCancel)}</button>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    let (destination, id) = (d.destination.clone(), d.id.clone());
    dom! {
        <li class="p-3 space-y-1.5" data-soulseek="download" data-id={id} data-state={d.state.clone()}>
            <div class="flex flex-wrap items-baseline justify-between gap-2">
                <p class="text-sm text-white break-all">{destination}</p>
                <span class="text-xs font-semibold text-[var(--text-secondary)]" data-soulseek="state">{state}</span>
            </div>
            <p class="text-xs text-[var(--text-muted)]">{details}</p>
            {reason}
            {pending}
            {actions}
        </li>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(role: &str, kind: &str, is_main: bool) -> Rc<MeResponse> {
        Rc::new(
            serde_json::from_value(serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000001", "username": "a", "role": role,
                "onboardingComplete": true, "createdAt": "now",
                "profile": {"id": "00000000-0000-0000-0000-000000000001", "name": "a", "kind": kind,
                    "avatar": null, "isMain": is_main, "createdAt": "now"}
            }))
            .unwrap(),
        )
    }

    #[test]
    fn only_the_admins_main_profile_gets_the_controls() {
        assert_eq!(
            allowed(&Resource::Ready(me("admin", "main", true))),
            Some(true)
        );
        for (role, kind, main) in [
            ("admin", "standard", false),
            ("admin", "kids", false),
            ("user", "main", true),
            ("user", "kids", false),
        ] {
            assert_eq!(
                allowed(&Resource::Ready(me(role, kind, main))),
                Some(false),
                "{role} {kind}"
            );
        }
        assert_eq!(allowed(&Resource::Loading), None);
        assert_eq!(allowed(&Resource::Error("offline".into())), None);
    }

    #[test]
    fn no_hardcoded_english_left_in_the_view() {
        let view = include_str!("soulseek.rs")
            .split("#[cfg(test)]")
            .next()
            .unwrap();
        for text in [
            "\"Search\"",
            "\"Download\"",
            "\"Cancel",
            "\"Refresh\"",
            "\"Artist",
            "\"Album",
            "aria-label=\"",
            "placeholder=\"",
        ] {
            assert!(!view.contains(text), "still hardcodes {text}");
        }
    }
}
