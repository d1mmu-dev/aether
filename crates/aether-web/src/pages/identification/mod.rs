//! `/identification[?album=<id>]`: the administrator's READ-ONLY review of metadata identification
//! (M10, D-315). It lists albums with their stored autotag state and attention issues, and shows one
//! album's tracks with the proposals already stored on the server.
//!
//! Never a write: only `GET /api/library/autotag/albums[/{id}]` are called. There are no search, apply,
//! skip or undo controls (a search can apply a proposal automatically under the server's settings), and
//! an album without stored proposals says so instead of querying MusicBrainz.
//!
//! Only the administrator's main profile gets the review; nothing is requested from the autotag routes
//! before `/api/auth/me` says so (the server's admin-only routes stay the authority). List and detail
//! requests are fenced separately: the newest filter/page and the newest selection win, and leaving the
//! page drops every late reply. No polling: Refresh and Retry are explicit.
pub mod present;

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Reactive, Resource, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::client::load;
use crate::api::identification::{
    self as api, AlbumDetail, AlbumList, AlbumRow, Candidate, ListQuery, PAGE_SIZE,
    RECOMMENDATIONS, STATES,
};
use crate::i18n::{self, Msg};
use crate::route::Route;
use crate::ui::{BTN_PRIMARY, Ctx, INPUT, error_row, flag, flag_now, format_time, loading_row};
use present::{
    Fence, changed, distance_text, field_msg, issue_msg, label, length_text, origin_msg,
    recommendation_msg, state_msg, track_label, value_text,
};

const BUTTON: &str = "inline-flex items-center justify-center rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:border-brand disabled:opacity-50 disabled:cursor-not-allowed";
const CHIP: &str = "inline-flex items-center gap-1 rounded-full border border-white/15 bg-white/5 px-2 py-0.5 text-xs text-[var(--text-secondary)]";
const WARN_CHIP: &str = "inline-flex items-center rounded-full border border-warning/40 px-2 py-0.5 text-xs text-warning";
const MUTED: &str = "text-sm text-[var(--text-muted)]";
const CARD: &str = "rounded-lg border border-white/10 bg-white/5 p-4 space-y-3";
const H3: &str = "text-base font-semibold text-white";
const TH: &str = "px-2 py-1 text-left text-xs font-medium text-[var(--text-muted)]";
const TD: &str = "px-2 py-1 align-top text-sm text-white break-words";

/// Loading / ready / error of one request. Replies are new snapshots, so `Ready` compares by identity
/// (the DTOs need no presentation-only equality).
enum Load<T> {
    Idle,
    Loading,
    Ready(Rc<T>),
    Error(String),
}

impl<T> Clone for Load<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Idle => Self::Idle,
            Self::Loading => Self::Loading,
            Self::Ready(data) => Self::Ready(data.clone()),
            Self::Error(message) => Self::Error(message.clone()),
        }
    }
}

impl<T> PartialEq for Load<T> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Idle, Self::Idle) | (Self::Loading, Self::Loading) => true,
            (Self::Ready(a), Self::Ready(b)) => Rc::ptr_eq(a, b),
            (Self::Error(a), Self::Error(b)) => a == b,
            _ => false,
        }
    }
}

/// The album shown in the detail and the candidate asked for (`None` = the server's chosen/best one).
type Shown = Option<(String, Option<String>)>;

/// One mounted review (admin only). Clones share everything.
#[derive(Clone)]
struct Review {
    ctx: Ctx,
    /// Cleared when the review is removed from the page.
    alive: Rc<Cell<bool>>,
    /// The search text being typed; it is only used when the form is submitted.
    draft: Value<String>,
    /// What the list shows (the last submitted text, filters and page).
    query: Value<ListQuery>,
    list: Value<Load<AlbumList>>,
    list_fence: Fence,
    detail: Value<Load<AlbumDetail>>,
    detail_fence: Fence,
    shown: Rc<RefCell<Shown>>,
}

impl Review {
    fn load_list(&self, query: ListQuery) {
        if !self.alive.get() {
            return;
        }
        let ticket = self.list_fence.begin();
        self.query.set(query.clone());
        self.list.set(Load::Loading);
        let review = self.clone();
        get_driver().spawn(async move {
            let reply = api::albums(&review.ctx.client, &query).await;
            if !review.list_fence.current(ticket) {
                return;
            }
            review.list.set(match reply {
                Ok(list) => Load::Ready(Rc::new(list)),
                Err(error) => Load::Error(error.message),
            });
        });
    }

    fn reload_list(&self) {
        let query = transaction(|c| self.query.get(c));
        self.load_list(query);
    }

    /// Shows `album` (or nothing), with `candidate` instead of the server's chosen/best proposal.
    fn load_detail(&self, album: Option<String>, candidate: Option<String>) {
        if !self.alive.get() {
            return;
        }
        let ticket = self.detail_fence.begin();
        *self.shown.borrow_mut() = album.clone().map(|a| (a, candidate.clone()));
        let Some(album) = album else {
            self.detail.set(Load::Idle);
            return;
        };
        self.detail.set(Load::Loading);
        let review = self.clone();
        get_driver().spawn(async move {
            let reply = api::album(&review.ctx.client, &album, candidate.as_deref()).await;
            if !review.detail_fence.current(ticket) {
                return;
            }
            review.detail.set(match reply {
                Ok(detail) => Load::Ready(Rc::new(detail)),
                Err(error) => Load::Error(error.message),
            });
        });
    }

    fn reload_detail(&self) {
        let shown = self.shown.borrow().clone();
        match shown {
            Some((album, candidate)) => self.load_detail(Some(album), candidate),
            None => self.load_detail(None, None),
        }
    }
}

fn allowed(me: &Resource<Rc<MeResponse>>) -> Option<bool> {
    match me {
        Resource::Ready(me) => Some(crate::auth::is_admin(me)),
        _ => None,
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let me = load(bind!(ctx, async move {
        ctx.client.get::<MeResponse>("/api/auth/me").await
    }));
    let body = me.render_value(bind!(ctx, |state: Resource<Rc<MeResponse>>| {
        match (allowed(&state), state) {
            (Some(true), _) => review(&ctx),
            (Some(false), _) => {
                dom! { <p role="status" class={MUTED} data-identification="admin-only">{ctx.prefs.text(Msg::IdentAdminOnly)}</p> }
            }
            (None, Resource::Error(message)) => error_row(message),
            (None, _) => loading_row(&ctx.prefs),
        }
    }));
    dom! {
        <div class="page-shell py-8 space-y-6" data-testid="identification-page">
            <header class="space-y-2">
                <h1 class="text-2xl font-bold text-white">{ctx.prefs.text(Msg::IdentTitle)}</h1>
                <p class="text-sm text-[var(--text-secondary)] max-w-3xl">{ctx.prefs.text(Msg::IdentIntro)}</p>
                <p role="note" data-testid="identification-readonly"
                    class="inline-flex max-w-3xl rounded-lg border border-brand/30 bg-brand/10 px-3 py-2 text-sm text-white">
                    {ctx.prefs.text(Msg::IdentReadOnly)}
                </p>
            </header>
            {body}
        </div>
    }
}

/// The admin's review. Its first list request starts here, i.e. only after the role check.
fn review(ctx: &Ctx) -> DomNode {
    let alive = Rc::new(Cell::new(true));
    let r = Review {
        ctx: ctx.clone(),
        alive: alive.clone(),
        draft: Value::new(String::new()),
        query: Value::new(ListQuery::default()),
        list: Value::new(Load::Loading),
        list_fence: Fence::new(alive.clone()),
        detail: Value::new(Load::Idle),
        detail_fence: Fence::new(alive.clone()),
        shown: Rc::new(RefCell::new(None)),
    };
    // `?album=` is the selection; the page stays mounted while it changes (`Route::page`).
    let selected = Computed::from(bind!(ctx, |c| match ctx.router.get(c) {
        Route::Identification { album } => album,
        _ => None,
    }));
    let follow = selected
        .clone()
        .subscribe(bind!(r, |album: Option<String>| {
            // Writes are not allowed inside a subscription: defer them.
            get_driver().spawn(bind!(r, async move { r.load_detail(album, None) }));
        }));
    if get_driver().is_browser() {
        get_driver().spawn(bind!(r, async move { r.load_list(ListQuery::default()) }));
    }
    let refresh = bind!(r, |_| {
        r.reload_list();
        r.reload_detail();
    });
    let root = DomElement::new("div").attr_static("class", "space-y-6");
    root.append_drop_resource(follow);
    root.append_drop_resource(DropResource::new(bind!(alive, || alive.set(false))));
    root.child(filters(&r))
        .child(dom! {
            <div class="flex justify-end">
                <button type="button" class={BUTTON} on_click={refresh} data-identification="refresh">{ctx.prefs.text(Msg::IdentRefresh)}</button>
            </div>
        })
        .child(dom! {
            <div class="grid gap-6 lg:grid-cols-[minmax(0,2fr)_minmax(0,3fr)]">
                {list_view(&r, selected.clone())}
                {detail_view(&r)}
            </div>
        })
        .into()
}

fn filters(r: &Review) -> DomNode {
    let ctx = &r.ctx;
    let submit = bind!(r, || {
        let q = transaction(|c| r.draft.get(c));
        let mut query = transaction(|c| r.query.get(c));
        query.q = q.trim().to_owned();
        query.offset = 0;
        r.load_list(query);
    });
    let states: Vec<Option<&'static str>> = std::iter::once(None).chain(STATES.map(Some)).collect();
    let levels: Vec<Option<&'static str>> = std::iter::once(None)
        .chain(RECOMMENDATIONS.map(Some))
        .collect();
    let state_buttons = filter_group(
        r,
        &states,
        |q| q.state,
        |q, v| q.state = v,
        state_msg,
        "state",
    );
    let rec_buttons = filter_group(
        r,
        &levels,
        |q| q.recommendation,
        |q, v| q.recommendation = v,
        recommendation_msg,
        "recommendation",
    );
    dom! {
        <section class="space-y-3" data-identification="filters">
            <form class="flex flex-col sm:flex-row gap-2 max-w-3xl" on_submit={submit} data-identification="search-form">
                <input id="identification-query" type="search" name="identification-query" autocomplete="off" spellcheck="false"
                    aria-label={ctx.prefs.text(Msg::IdentSearchLabel)} placeholder={ctx.prefs.text(Msg::IdentSearchLabel)}
                    class={INPUT} value={r.draft.to_computed()}
                    on_input={bind!(r, |v: String| r.draft.set(v))} />
                <button type="submit" class={BTN_PRIMARY}>{ctx.prefs.text(Msg::IdentShow)}</button>
            </form>
            <div class="space-y-1">
                <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::IdentStateFilter)}</p>
                {state_buttons}
            </div>
            <div class="space-y-1">
                <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::IdentRecommendationFilter)}</p>
                {rec_buttons}
            </div>
        </section>
    }
}

/// One row of filter buttons (`All` first); a click shows the first page with that filter.
fn filter_group(
    r: &Review,
    options: &[Option<&'static str>],
    get: fn(&ListQuery) -> Option<&'static str>,
    set: fn(&mut ListQuery, Option<&'static str>),
    msg: fn(&str) -> Option<Msg>,
    key: &'static str,
) -> DomNode {
    let buttons: Vec<DomNode> = options
        .iter()
        .map(|&option| {
            let pressed = r.query.map(move |q| get(&q) == option);
            let text = match option {
                None => r.ctx.prefs.text(Msg::IdentAll),
                Some(code) => r.ctx.prefs.format(move |l| label(l, code, msg)),
            };
            let click = bind!(r, |_| {
                let mut query = transaction(|c| r.query.get(c));
                set(&mut query, option);
                query.offset = 0;
                r.load_list(query);
            });
            dom! { <button type="button" class={BUTTON} aria-pressed={flag(pressed)} on_click={click}
                data-filter={key} data-value={option.unwrap_or("all")}>{text}</button> }
        })
        .collect();
    dom! { <div class="flex flex-wrap gap-2" role="group">{..buttons}</div> }
}

fn list_view(r: &Review, selected: Computed<Option<String>>) -> DomNode {
    let ctx = r.ctx.clone();
    let body = r.list.render_value(bind!(r, ctx, selected, |state: Load<AlbumList>| match state {
        Load::Idle | Load::Loading => dom! { <p role="status" class={MUTED} data-identification="list-loading">{ctx.prefs.text(Msg::Loading)}</p> },
        Load::Error(message) => dom! { <div class="space-y-3" data-identification="list-error">
            <p role="alert" class="text-sm text-danger-light">{message}</p>
            <button type="button" class={BUTTON} on_click={bind!(r, |_| r.reload_list())}>{ctx.prefs.text(Msg::Retry)}</button>
        </div> },
        Load::Ready(list) if list.albums.is_empty() => dom! { <p role="status" class={MUTED} data-identification="list-empty">{ctx.prefs.text(Msg::IdentEmptyList)}</p> },
        Load::Ready(list) => {
            let rows: Vec<DomNode> = list.albums.iter().map(|row| album_row(&ctx, row, selected.clone())).collect();
            let offset = transaction(|c| r.query.get(c)).offset;
            dom! { <div class="space-y-3" data-identification="list-ready">
                <ul class="divide-y divide-white/5 rounded-lg border border-white/10">{..rows}</ul>
                {pager(&r, offset, list.albums.len(), list.total)}
            </div> }
        }
    }));
    dom! {
        <section class="space-y-3 min-w-0" aria-labelledby="identification-albums-heading">
            <h2 id="identification-albums-heading" class="text-lg font-semibold text-white">{ctx.prefs.text(Msg::IdentAlbums)}</h2>
            {body}
        </section>
    }
}

fn album_row(ctx: &Ctx, row: &AlbumRow, selected: Computed<Option<String>>) -> DomNode {
    let id = row.album_id.clone();
    let current = {
        let id = id.clone();
        selected.map(move |s| (s.as_deref() == Some(id.as_str())).then(|| "true".to_owned()))
    };
    let href = Route::Identification {
        album: Some(id.clone()),
    }
    .to_string();
    let title = match row.year {
        Some(year) => format!("{} ({year})", row.album),
        None => row.album.clone(),
    };
    let artist = row.artist.clone();
    let tracks = row.track_count;
    let count = ctx.prefs.format(move |l| i18n::track_count(l, tracks));
    let mut chips = vec![state_chip(ctx, &row.state)];
    if let Some(rec) = row.recommendation.as_deref() {
        chips.push(recommendation_chip(ctx, rec));
    }
    if let Some(distance) = row.distance {
        chips.push(distance_chip(ctx, distance));
    }
    for issue in &row.issues {
        let issue = issue.clone();
        let text = ctx.prefs.format(move |l| label(l, &issue, issue_msg));
        chips.push(dom! { <span class={WARN_CHIP} data-identification="issue">{text}</span> });
    }
    dom! {
        <li>
            <a href={href} data-testid="identification-row" data-album-id={id} aria-current={current}
                class="block px-3 py-2 hover:bg-white/5 aria-[current=true]:bg-brand/10">
                <p class="text-sm font-medium text-white break-words">{title}</p>
                <p class="text-xs text-[var(--text-secondary)] break-words">{artist}{" · "}{count}</p>
                <div class="mt-1 flex flex-wrap gap-1">{..chips}</div>
            </a>
        </li>
    }
}

fn state_chip(ctx: &Ctx, state: &str) -> DomNode {
    let state = state.to_owned();
    let text = ctx.prefs.format(move |l| label(l, &state, state_msg));
    dom! { <span class={CHIP} data-identification="state">{text}</span> }
}

fn recommendation_chip(ctx: &Ctx, level: &str) -> DomNode {
    let level = level.to_owned();
    let text = ctx
        .prefs
        .format(move |l| label(l, &level, recommendation_msg));
    dom! { <span class={CHIP} data-identification="recommendation">{text}</span> }
}

fn distance_chip(ctx: &Ctx, distance: f64) -> DomNode {
    let distance = distance_text(distance);
    dom! { <span class={CHIP}><span>{ctx.prefs.text(Msg::IdentDistance)}</span><span class="tabular-nums">{distance}</span></span> }
}

fn pager(r: &Review, offset: i64, shown: usize, total: i64) -> DomNode {
    let pages = crate::ui::total_pages(total, PAGE_SIZE);
    let page = offset / PAGE_SIZE + 1;
    let go = |target: i64| {
        bind!(r, |_| {
            let mut query = transaction(|c| r.query.get(c));
            query.offset = target.max(0);
            r.load_list(query);
        })
    };
    let (prev, next) = (go(offset - PAGE_SIZE), go(offset + PAGE_SIZE));
    let position = r.ctx.prefs.format(move |l| i18n::page_of(l, page, pages));
    let range = r
        .ctx
        .prefs
        .format(move |l| i18n::page_range(l, offset, shown, total));
    let at_last = !crate::ui::has_next(offset, shown, total);
    dom! {
        <nav class="flex flex-wrap items-center gap-2" aria-label={r.ctx.prefs.text(Msg::Pagination)} data-identification="pager">
            <button type="button" class={BUTTON} on_click={prev} disabled={flag_now(offset <= 0)} data-identification="previous">{r.ctx.prefs.text(Msg::PreviousPage)}</button>
            <span class="text-sm text-[var(--text-secondary)] tabular-nums">{position}</span>
            <button type="button" class={BUTTON} on_click={next} disabled={flag_now(at_last)} data-identification="next">{r.ctx.prefs.text(Msg::NextPage)}</button>
            <span class="text-xs text-[var(--text-muted)]">{range}</span>
        </nav>
    }
}

fn detail_view(r: &Review) -> DomNode {
    let ctx = r.ctx.clone();
    let body = r.detail.render_value(bind!(r, ctx, |state: Load<AlbumDetail>| match state {
        Load::Idle => dom! { <p class={MUTED} data-identification="choose">{ctx.prefs.text(Msg::IdentChooseAlbum)}</p> },
        Load::Loading => dom! { <p role="status" class={MUTED} data-identification="detail-loading">{ctx.prefs.text(Msg::Loading)}</p> },
        Load::Error(message) => dom! { <div class="space-y-3" data-identification="detail-error">
            <p role="alert" class="text-sm text-danger-light">{message}</p>
            <button type="button" class={BUTTON} on_click={bind!(r, |_| r.reload_detail())}>{ctx.prefs.text(Msg::Retry)}</button>
        </div> },
        Load::Ready(detail) => album_detail(&r, &detail),
    }));
    dom! { <section class="space-y-4 min-w-0" data-testid="identification-detail">{body}</section> }
}

fn album_detail(r: &Review, detail: &AlbumDetail) -> DomNode {
    let ctx = &r.ctx;
    let album = &detail.album;
    let title = match album.year {
        Some(year) => format!("{} ({year})", album.title),
        None => album.title.clone(),
    };
    let artist = album.artist.clone();
    let mut chips = vec![state_chip(ctx, &detail.state)];
    if let Some(rec) = detail.recommendation.as_deref() {
        chips.push(recommendation_chip(ctx, rec));
    }
    let root = DomElement::new("div")
        .attr_static("class", "space-y-4")
        .attr("data-album-id", album.id.clone());
    root.add_child(dom! {
        <div class="space-y-1">
            <h2 class="text-xl font-semibold text-white break-words">{title}</h2>
            <p class="text-sm text-[var(--text-secondary)] break-words">{artist}</p>
            <div class="flex flex-wrap gap-1">{..chips}</div>
        </div>
    });
    if let Some(error) = detail.error.clone() {
        // The server's diagnostic, shown as received.
        root.add_child(dom! { <p role="alert" class="text-sm text-danger-light" data-identification="last-error">
            <span>{ctx.prefs.text(Msg::IdentLastError)}</span>{": "}<span class="break-words">{error}</span></p> });
    }
    if detail.user_mbid_kept {
        root.add_child(dom! { <p role="note" class="text-sm text-white rounded-lg border border-white/15 px-3 py-2" data-identification="user-mbid-kept">{ctx.prefs.text(Msg::IdentUserMbidKept)}</p> });
    }
    root.add_child(tracks(ctx, detail));
    if detail.candidates.is_empty() {
        root.add_child(dom! { <p role="status" class="text-sm text-white rounded-lg border border-white/15 bg-white/5 px-3 py-2" data-identification="no-proposals">{ctx.prefs.text(Msg::IdentNoProposals)}</p> });
    } else {
        root.add_child(candidates(r, detail));
    }
    root.add_child(selection(ctx, detail));
    root.into()
}

fn tracks(ctx: &Ctx, detail: &AlbumDetail) -> DomNode {
    let rows: Vec<DomNode> = detail
        .album
        .tracks
        .iter()
        .map(|t| {
            let number = format!("{}-{:02}", t.disc, t.track_no);
            let (title, artist, path) = (t.title.clone(), t.artist.clone(), t.path.clone());
            let duration = format_time(t.duration as f64);
            let mbid = t.recording_mbid.clone().unwrap_or_else(|| "—".to_owned());
            dom! { <tr data-testid="identification-track" data-track-id={t.id.clone()}>
                <td class={TD}><span class="tabular-nums whitespace-nowrap">{number}</span></td>
                <td class={TD}><p>{title}</p><p class="text-xs text-[var(--text-muted)] break-all">{path}</p></td>
                <td class={TD}>{artist}</td>
                <td class={TD}><span class="tabular-nums">{duration}</span></td>
                <td class={TD}><span class="text-xs text-[var(--text-muted)] break-all">{mbid}</span></td>
            </tr> }
        })
        .collect();
    dom! {
        <div class={CARD} data-identification="tracks">
            <h3 class={H3}>{ctx.prefs.text(Msg::IdentTracks)}</h3>
            <div class="overflow-x-auto"><table class="w-full">
                <thead><tr>
                    <th class={TH}>{"#"}</th>
                    <th class={TH}>{ctx.prefs.text(Msg::IdentFieldTitle)}</th>
                    <th class={TH}>{ctx.prefs.text(Msg::IdentFieldArtist)}</th>
                    <th class={TH}>{ctx.prefs.text(Msg::IdentLength)}</th>
                    <th class={TH}>{ctx.prefs.text(Msg::IdentFieldRecordingMbid)}</th>
                </tr></thead>
                <tbody>{..rows}</tbody>
            </table></div>
        </div>
    }
}

fn candidates(r: &Review, detail: &AlbumDetail) -> DomNode {
    let ctx = &r.ctx;
    let shown = detail.selected.as_ref().map(|s| s.candidate_id.as_str());
    let items: Vec<DomNode> = detail
        .candidates
        .iter()
        .map(|c| candidate(r, c, shown == Some(c.id.as_str()), &detail.album.id))
        .collect();
    dom! {
        <div class={CARD} data-identification="candidates">
            <h3 class={H3}>{ctx.prefs.text(Msg::IdentCandidates)}</h3>
            <ul class="space-y-2">{..items}</ul>
        </div>
    }
}

/// Release facts as one line: date, country, media, label, catalogue number, barcode.
fn release_facts(c: &Candidate) -> String {
    let media = c
        .media
        .iter()
        .map(|m| m.as_deref().unwrap_or("?"))
        .collect::<Vec<_>>()
        .join(" + ");
    [
        c.date.as_deref(),
        c.country.as_deref(),
        Some(media.as_str()).filter(|m| !m.is_empty()),
        c.label.as_deref(),
        c.catalog_number.as_deref(),
        c.barcode.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

fn candidate(r: &Review, c: &Candidate, shown: bool, album: &str) -> DomNode {
    let ctx = &r.ctx;
    let click = {
        let (album, id) = (album.to_owned(), c.id.clone());
        bind!(r, |_| r.load_detail(Some(album.clone()), Some(id.clone())))
    };
    let facts = release_facts(c);
    let (title, artist, release) = (c.title.clone(), c.artist.clone(), c.release_mbid.clone());
    let tracks = c.track_count as i64;
    let count = ctx.prefs.format(move |l| i18n::track_count(l, tracks));
    let origin = c.origin.clone();
    let origin_text = ctx.prefs.format(move |l| label(l, &origin, origin_msg));
    let penalties = c
        .penalties
        .iter()
        .map(|(k, v)| format!("{k} {}", distance_text(*v)))
        .collect::<Vec<_>>()
        .join(", ");
    let stale = if c.stale {
        dom! { <span class={WARN_CHIP} data-identification="stale">{ctx.prefs.text(Msg::IdentStale)}</span> }
    } else {
        dom! { <span class="hidden" /> }
    };
    let shown_badge = if shown {
        dom! { <span class={CHIP} data-identification="shown">{ctx.prefs.text(Msg::IdentShown)}</span> }
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! {
        <li>
            <button type="button" on_click={click} aria-pressed={flag_now(shown)}
                data-testid="identification-candidate" data-candidate-id={c.id.clone()}
                class="w-full text-left rounded-lg border border-white/10 px-3 py-2 hover:bg-white/5 aria-pressed:border-brand aria-pressed:bg-brand/10">
                <p class="text-sm font-medium text-white break-words">{title}</p>
                <p class="text-xs text-[var(--text-secondary)] break-words">{artist}{" · "}{count}</p>
                <p class="text-xs text-[var(--text-muted)] break-words">{facts}</p>
                <p class="text-xs text-[var(--text-muted)] break-all">{release}</p>
                <div class="mt-1 flex flex-wrap gap-1">
                    {recommendation_chip(ctx, &c.recommendation)}
                    <span class={CHIP}>{origin_text}</span>
                    {distance_chip(ctx, c.distance)}
                    {shown_badge}
                    {stale}
                </div>
                <p class="text-xs text-[var(--text-muted)] break-words"><span>{ctx.prefs.text(Msg::IdentPenalties)}</span>{": "}{penalties}</p>
            </button>
        </li>
    }
}

/// The shown proposal: conflict, changed fields, mapping, missing and extra tracks.
fn selection(ctx: &Ctx, detail: &AlbumDetail) -> DomNode {
    let Some(selected) = detail.selected.as_ref() else {
        return dom! { <span class="hidden" /> };
    };
    let root = DomElement::new("div")
        .attr_static("class", "space-y-4")
        .attr_static("data-identification", "selection")
        .attr("data-candidate-id", selected.candidate_id.clone());
    if let Some(conflict) = detail.conflict.as_ref() {
        let other = match conflict.year {
            Some(year) => format!("{} — {} ({year})", conflict.artist, conflict.title),
            None => format!("{} — {}", conflict.artist, conflict.title),
        };
        let href = Route::Identification {
            album: Some(conflict.album_id.clone()),
        }
        .to_string();
        root.add_child(dom! { <div role="alert" class="rounded-lg border border-warning/40 px-3 py-2 text-sm text-warning space-y-1" data-identification="conflict">
            <p>{ctx.prefs.text(Msg::IdentConflict)}</p>
            <a href={href} class="block text-white underline break-words" data-album-id={conflict.album_id.clone()}>{other}</a></div> });
    }
    root.add_child(changes_table(ctx, detail, &selected.changes));
    root.add_child(mapping_table(ctx, &selected.mapping));
    if !selected.missing.is_empty() {
        let items: Vec<DomNode> = selected
            .missing
            .iter()
            .map(|t| {
                let text = format!(
                    "{}-{:02} {} ({})",
                    t.medium,
                    t.position,
                    t.title,
                    length_text(t.length)
                );
                dom! { <li class="text-sm text-white" data-identification="missing">{text}</li> }
            })
            .collect();
        root.add_child(dom! { <div class={CARD}><h3 class={H3}>{ctx.prefs.text(Msg::IdentMissing)}</h3><ul class="space-y-1">{..items}</ul></div> });
    }
    if !selected.extra.is_empty() {
        let items: Vec<DomNode> = selected
            .extra
            .iter()
            .map(|id| {
                let text = track_label(detail, id);
                dom! { <li class="text-sm text-white" data-identification="extra">{text}</li> }
            })
            .collect();
        root.add_child(dom! { <div class={CARD}><h3 class={H3}>{ctx.prefs.text(Msg::IdentExtra)}</h3><ul class="space-y-1">{..items}</ul></div> });
    }
    root.into()
}

fn changes_table(ctx: &Ctx, detail: &AlbumDetail, all: &[api::Change]) -> DomNode {
    let changes = changed(all);
    let body = if changes.is_empty() {
        dom! { <p class={MUTED} data-identification="no-changes">{ctx.prefs.text(Msg::IdentNoChanges)}</p> }
    } else {
        let rows: Vec<DomNode> = changes
            .iter()
            .map(|change| {
                let target = match change.track_id.as_deref() {
                    Some(id) => {
                        let text = track_label(detail, id);
                        ctx.prefs.format(move |_| text.clone())
                    }
                    None => ctx.prefs.text(Msg::IdentWholeAlbum),
                };
                let field = change.field.clone();
                let field_text = ctx.prefs.format(move |l| label(l, &field, field_msg));
                let (current, proposed) = (change.current.clone(), change.proposed.clone());
                let current = ctx.prefs.format(move |l| value_text(l, &current));
                let proposed = ctx.prefs.format(move |l| value_text(l, &proposed));
                dom! { <tr data-identification="change" data-field={change.field.clone()}>
                    <td class={TD}>{target}</td><td class={TD}>{field_text}</td>
                    <td class={TD}><span class="text-[var(--text-secondary)]">{current}</span></td>
                    <td class={TD}><span class="text-brand">{proposed}</span></td>
                </tr> }
            })
            .collect();
        dom! { <div class="overflow-x-auto"><table class="w-full">
            <thead><tr>
                <th class={TH}>{ctx.prefs.text(Msg::IdentTarget)}</th><th class={TH}>{ctx.prefs.text(Msg::IdentField)}</th>
                <th class={TH}>{ctx.prefs.text(Msg::IdentCurrent)}</th><th class={TH}>{ctx.prefs.text(Msg::IdentProposed)}</th>
            </tr></thead>
            <tbody>{..rows}</tbody>
        </table></div> }
    };
    dom! { <div class={CARD} data-identification="changes"><h3 class={H3}>{ctx.prefs.text(Msg::IdentChanges)}</h3>{body}</div> }
}

fn mapping_table(ctx: &Ctx, mapping: &[api::Mapped]) -> DomNode {
    let rows: Vec<DomNode> = mapping
        .iter()
        .map(|m| {
            let local = format!(
                "{}-{:02} {} ({})",
                m.local.disc,
                m.local.track_no,
                m.local.title,
                format_time(m.local.duration as f64)
            );
            let release = format!(
                "{}-{:02} {} ({})",
                m.release.medium,
                m.release.position,
                m.release.title,
                length_text(m.release.length)
            );
            let distance = distance_text(m.distance);
            dom! { <tr data-identification="mapping" data-track-id={m.track_id.clone()}>
                <td class={TD}>{local}</td><td class={TD}>{release}</td>
                <td class={TD}><span class="tabular-nums">{distance}</span></td>
            </tr> }
        })
        .collect();
    dom! { <div class={CARD} data-identification="mapping-table">
    <h3 class={H3}>{ctx.prefs.text(Msg::IdentMapping)}</h3>
    <div class="overflow-x-auto"><table class="w-full">
        <thead><tr><th class={TH}>{ctx.prefs.text(Msg::IdentLocal)}</th><th class={TH}>{ctx.prefs.text(Msg::IdentRelease)}</th><th class={TH}>{ctx.prefs.text(Msg::IdentDistance)}</th></tr></thead>
        <tbody>{..rows}</tbody>
    </table></div></div> }
}
