//! `/library-health`: the administrator's library health (D-417). Cards count the albums without a cover,
//! with songs missing lyrics, without a MusicBrainz release, the songs whose files went missing and the
//! files the scanner could not read; a card opens its list (unreadable files: Settings > Library, where they
//! can be read again; duplicates: their own page). Each row links to its album and offers the fix that
//! already exists: queue the cover fetch (artist enrichment), fetch the lyrics song by song (LRCLIB on
//! demand), or open the album in identification.
//!
//! Only the administrator's main profile gets the page; nothing is requested before `/api/auth/me` says so.
//! Late replies are fenced; leaving the page stops them.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::auth::MeResponse;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Resource, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::library_health::{self as api, Counts, Issue, Item};
use crate::i18n::{self, Msg};
use crate::pages::identification::present::Fence;
use crate::route::Route;
use crate::ui::{Ctx, error_row, flag, loading_row};

const BUTTON: &str = "inline-flex items-center justify-center rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 disabled:opacity-50 disabled:cursor-not-allowed";
const CHIP: &str = "inline-flex items-center rounded-full border border-white/15 bg-white/5 px-2 py-0.5 text-xs text-[var(--text-secondary)]";
const MUTED: &str = "text-sm text-[var(--text-muted)]";
const CARD: &str =
    "flex flex-col items-start justify-start gap-1 rounded-lg border p-4 text-left min-w-0";

#[derive(Clone)]
struct Shown {
    items: Rc<Vec<Item>>,
    total: i64,
}

impl PartialEq for Shown {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.items, &other.items) && self.total == other.total
    }
}

#[derive(Clone, PartialEq)]
enum State {
    Loading,
    Ready(Shown),
    Failed(String),
}

/// One row's fix, while and after it runs.
#[derive(Clone, PartialEq)]
enum Fix {
    Idle,
    Working(usize, usize),
    Done(Msg),
    Failed(String),
}

#[derive(Clone)]
struct Health {
    ctx: Ctx,
    alive: Rc<Cell<bool>>,
    issue: Value<Issue>,
    counts: Value<Option<Result<Counts, String>>>,
    state: Value<State>,
    fence: Fence,
}

fn title(issue: Issue) -> Msg {
    match issue {
        Issue::NoCover => Msg::HealthNoCover,
        Issue::NoLyrics => Msg::HealthNoLyrics,
        Issue::NoMbid => Msg::HealthNoMbid,
        Issue::Missing => Msg::HealthMissing,
    }
}

impl Health {
    fn spawn(&self, f: impl std::future::Future<Output = ()> + 'static) {
        if self.alive.get() {
            get_driver().spawn(f);
        }
    }

    fn load_counts(&self) {
        let o = self.clone();
        self.spawn(async move {
            let reply = api::counts(&o.ctx.client).await;
            if o.alive.get() {
                o.counts.set(Some(reply.map_err(|e| e.message)));
            }
        });
    }

    /// Reads the open list again from the start, at least `want` items.
    fn load(&self, want: usize) {
        let ticket = self.fence.begin();
        let o = self.clone();
        self.spawn(async move {
            let issue = transaction(|c| o.issue.get(c));
            let mut items = Vec::new();
            loop {
                let reply = api::page(&o.ctx.client, issue, items.len() as i64).await;
                if !o.fence.current(ticket) {
                    return;
                }
                match reply {
                    Ok(page) => {
                        let got = page.items.len();
                        items.extend(page.items);
                        if got == 0 || items.len() >= want || items.len() as i64 >= page.total {
                            o.state.set(State::Ready(Shown {
                                items: Rc::new(items),
                                total: page.total,
                            }));
                            return;
                        }
                    }
                    Err(e) => {
                        o.state.set(State::Failed(e.message));
                        return;
                    }
                }
            }
        });
    }

    fn shown(&self) -> usize {
        match transaction(|c| self.state.get(c)) {
            State::Ready(s) => s.items.len(),
            _ => 0,
        }
    }

    fn open(&self, issue: Issue) {
        if transaction(|c| self.issue.get(c)) == issue {
            return;
        }
        self.issue.set(issue);
        self.state.set(State::Loading);
        self.load(0);
    }

    fn queue_cover(&self, album: String, fix: Value<Fix>) {
        fix.set(Fix::Working(0, 1));
        let o = self.clone();
        self.spawn(async move {
            let reply = api::queue_cover(&o.ctx.client, &album).await;
            if !o.alive.get() {
                return;
            }
            fix.set(match reply {
                Ok(q) if q.queued => Fix::Done(Msg::HealthCoverQueued),
                Ok(_) => Fix::Done(Msg::HealthCoverNotNow),
                Err(e) => Fix::Failed(e.message),
            });
        });
    }

    fn fetch_lyrics(&self, tracks: Vec<String>, fix: Value<Fix>) {
        let n = tracks.len();
        fix.set(Fix::Working(0, n));
        let o = self.clone();
        self.spawn(async move {
            let progress = bind!(fix, |done| fix.set(Fix::Working(done, n)));
            let reply = api::fetch_lyrics(&o.ctx.client, &tracks, progress).await;
            if !o.alive.get() {
                return;
            }
            match reply {
                Ok(()) => {
                    o.ctx.notify(o.ctx.prefs.now(Msg::HealthLyricsDone));
                    o.load_counts();
                    o.load(o.shown());
                }
                Err(e) => fix.set(Fix::Failed(e.message)),
            }
        });
    }
}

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
            (Some(true), _) => page(&ctx),
            (Some(false), _) => {
                dom! { <p role="status" class={MUTED} data-health="admin-only">{ctx.prefs.text(Msg::HealthAdminOnly)}</p> }
            }
            (None, Resource::Error(message)) => error_row(message),
            (None, _) => loading_row(&ctx.prefs),
        }
    }));
    dom! {
        <div class="page-shell py-8 pb-32 space-y-6" data-testid="library-health-page">
            <header class="space-y-2">
                <h1 class="text-2xl font-bold text-white">{ctx.prefs.text(Msg::HealthTitle)}</h1>
                <p class="text-sm text-[var(--text-secondary)] max-w-3xl">{ctx.prefs.text(Msg::HealthIntro)}</p>
            </header>
            {body}
        </div>
    }
}

/// The admin's page. Its first requests start here, i.e. only after the role check.
fn page(ctx: &Ctx) -> DomNode {
    let alive = Rc::new(Cell::new(true));
    let o = Health {
        ctx: ctx.clone(),
        alive: alive.clone(),
        issue: Value::new(Issue::NoCover),
        counts: Value::new(None),
        state: Value::new(State::Loading),
        fence: Fence::new(alive.clone()),
    };
    if get_driver().is_browser() {
        o.load_counts();
        o.load(0);
    }
    let cards = o
        .counts
        .render_value(bind!(o, |c: Option<Result<Counts, String>>| match c {
            None => loading_row(&o.ctx.prefs),
            Some(Err(message)) => error_row(message),
            Some(Ok(c)) => cards(&o, &c),
        }));
    let list = Computed::from(bind!(o, |c| (o.state.get(c), o.issue.get(c)))).render_value(bind!(
        o,
        |(state, issue): (State, Issue)| match state {
            State::Loading => loading_row(&o.ctx.prefs),
            State::Failed(message) => error_row(message),
            State::Ready(s) => list_view(&o, issue, &s),
        }
    ));
    let heading = o.issue.render_value(bind!(ctx, |issue: Issue| dom! {
        <h2 class="text-lg font-bold text-white" data-health="list-title">{ctx.prefs.text(title(issue))}</h2>
    }));
    let root = DomElement::new("div").attr_static("class", "space-y-6");
    root.append_drop_resource(DropResource::new(bind!(alive, || alive.set(false))));
    root.child(cards)
        .child(dom! { <section class="space-y-3" data-health="list">{heading}{list}</section> })
        .into()
}

fn cards(o: &Health, c: &Counts) -> DomNode {
    let ctx = &o.ctx;
    let mut out: Vec<DomNode> = Issue::ALL
        .into_iter()
        .map(|issue| {
            let n = c.issues.count(issue);
            let on = o.issue.map(move |i| i == issue);
            let class = on.map(move |on| {
                let tone = match (on, n) {
                    (true, _) => "border-brand bg-white/10",
                    (false, 0) => "border-white/10 bg-white/5 hover:bg-white/10",
                    (false, _) => "border-warning/40 bg-white/5 hover:bg-white/10",
                };
                format!("{CARD} {tone}")
            });
            dom! {
                <button type="button" class={class} aria-pressed={on.map(|on| on.to_string())}
                    data-health-card={issue.id()} on_click={bind!(o, |_| o.open(issue))}>
                    <span class="block text-2xl font-bold text-white tabular-nums" data-health="count">{n.to_string()}</span>
                    <span class="block text-sm text-[var(--text-secondary)]">{ctx.prefs.text(title(issue))}</span>
                </button>
            }
        })
        .collect();
    let unreadable = c.issues.unreadable;
    out.push(dom! {
        <a href="/settings#library" class={format!("{CARD} border-white/10 bg-white/5 hover:bg-white/10")} data-health-card="unreadable">
            <span class="block text-2xl font-bold text-white tabular-nums" data-health="count">{unreadable.to_string()}</span>
            <span class="block text-sm text-[var(--text-secondary)]">{ctx.prefs.text(Msg::HealthUnreadable)}</span>
        </a>
    });
    out.push(dom! {
        <a href={Route::Duplicates.to_string()} class={format!("{CARD} border-white/10 bg-white/5 hover:bg-white/10")} data-health-card="duplicates">
            <span class="block text-sm font-semibold text-white">{ctx.prefs.text(Msg::DupTitle)}</span>
            <span class="block text-sm text-[var(--text-secondary)]">{ctx.prefs.text(Msg::HealthDuplicatesHint)}</span>
        </a>
    });
    let (albums, tracks, lyr) = (c.albums, c.tracks, c.tracks_with_lyrics);
    dom! {
        <section class="space-y-3" data-health="summary">
            <p class="text-sm text-[var(--text-secondary)] tabular-nums" data-health="totals">{ctx.prefs.format(move |l| i18n::health_totals(l, albums, tracks, lyr))}</p>
            <div class="grid grid-cols-2 gap-3 sm:grid-cols-3 lg:grid-cols-6">{..out}</div>
            <p class={MUTED}>{ctx.prefs.text(Msg::HealthNotes)}</p>
        </section>
    }
}

fn list_view(o: &Health, issue: Issue, s: &Shown) -> DomNode {
    let ctx = &o.ctx;
    if s.items.is_empty() {
        return dom! { <p role="status" class="text-sm text-white" data-health="none">{ctx.prefs.text(Msg::HealthNone)}</p> };
    }
    let rows: Vec<DomNode> = s.items.iter().map(|i| row(o, issue, i)).collect();
    let root = DomElement::new("div").attr_static("class", "space-y-3");
    root.add_child(dom! { <ul class="divide-y divide-white/5 rounded-lg border border-white/10 bg-white/5 px-4">{..rows}</ul> });
    if (s.items.len() as i64) < s.total {
        let left = s.total - s.items.len() as i64;
        root.add_child(dom! { <button type="button" class={BUTTON} on_click={bind!(o, |_| o.load(o.shown() + api::PAGE as usize))} data-health="more">{ctx.prefs.format(move |l| i18n::health_more(l, left))}</button> });
    }
    root.into()
}

fn row(o: &Health, issue: Issue, i: &Item) -> DomNode {
    let ctx = &o.ctx;
    let album = Route::Album {
        id: i.album_id.clone(),
    }
    .to_string();
    let subtitle = match i.year {
        Some(y) => format!("{} · {y}", i.artist),
        None => i.artist.clone(),
    };
    let detail = match issue {
        Issue::Missing => {
            let track = i.track.clone().unwrap_or_default();
            let path = i.path.clone().unwrap_or_default();
            dom! { <div class="space-y-1 min-w-0">
                <p class="text-xs text-white break-words">{track}</p>
                <p class="text-xs text-[var(--text-muted)] break-all font-mono" data-health="path">{path}</p>
            </div> }
        }
        Issue::NoLyrics => {
            let (with, all) = (i.with_lyrics, i.tracks);
            dom! { <p><span class={CHIP} data-health="lyrics-share">{ctx.prefs.format(move |l| i18n::health_lyrics_share(l, with, all))}</span></p> }
        }
        _ => dom! { <span class="hidden" /> },
    };
    let fix = Value::new(Fix::Idle);
    let action = match issue {
        Issue::NoCover => {
            let id = i.album_id.clone();
            fix_button(
                o,
                &fix,
                Msg::HealthFetchCover,
                "fetch-cover",
                bind!(o, fix, |_| o.queue_cover(id.clone(), fix.clone())),
            )
        }
        Issue::NoLyrics if !i.without_lyrics.is_empty() => {
            let tracks = i.without_lyrics.clone();
            fix_button(
                o,
                &fix,
                Msg::HealthFetchLyrics,
                "fetch-lyrics",
                bind!(o, fix, |_| o.fetch_lyrics(tracks.clone(), fix.clone())),
            )
        }
        Issue::NoMbid => {
            let href = Route::Identification {
                album: Some(i.album_id.clone()),
            }
            .to_string();
            dom! { <a href={href} class={BUTTON} data-health="identify">{ctx.prefs.text(Msg::HealthIdentify)}</a> }
        }
        _ => dom! { <span class="hidden" /> },
    };
    dom! {
        <li class="flex flex-col gap-2 py-3 sm:flex-row sm:items-center min-w-0" data-health="item" data-album-id={i.album_id.clone()}>
            <div class="flex-1 min-w-0 space-y-1">
                <a href={album} class="text-sm font-semibold text-white hover:underline break-words" data-health="album-link">{i.title.clone()}</a>
                <p class="text-xs text-[var(--text-secondary)] break-words">{subtitle}</p>
                {detail}
            </div>
            <div class="shrink-0">{action}</div>
        </li>
    }
}

/// A row's fix button; while it runs and afterwards, its progress or outcome replaces the label.
fn fix_button(
    o: &Health,
    fix: &Value<Fix>,
    label: Msg,
    testid: &'static str,
    click: impl Fn(vertigo::ClickEvent) + 'static,
) -> DomNode {
    let text = Computed::from(bind!(o, fix, |c| {
        let locale = o.ctx.prefs.locale.get(c);
        match fix.get(c) {
            Fix::Idle => label.text(locale).to_owned(),
            Fix::Working(done, all) => i18n::health_working(locale, done, all),
            Fix::Done(msg) => msg.text(locale).to_owned(),
            Fix::Failed(message) => message,
        }
    }));
    let busy = fix.map(|f| f != Fix::Idle && !matches!(f, Fix::Failed(_)));
    let state = fix.map(|f| {
        match f {
            Fix::Idle => "idle",
            Fix::Working(..) => "working",
            Fix::Done(_) => "done",
            Fix::Failed(_) => "failed",
        }
        .to_owned()
    });
    dom! { <button type="button" class={BUTTON} data-health={testid} data-fix={state}
    disabled={flag(busy)} on_click={click}>{text}</button> }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_issue_has_its_title() {
        assert_eq!(title(Issue::NoCover), Msg::HealthNoCover);
        assert_eq!(title(Issue::NoLyrics), Msg::HealthNoLyrics);
        assert_eq!(title(Issue::NoMbid), Msg::HealthNoMbid);
        assert_eq!(title(Issue::Missing), Msg::HealthMissing);
    }

    #[test]
    fn progress_and_shares_read_well() {
        use i18n::Locale::{En, Pl};
        assert_eq!(i18n::health_working(Pl, 2, 5), "Pobieram… 2/5");
        assert_eq!(
            i18n::health_lyrics_share(En, 1, 3),
            "Lyrics for 1 of 3 songs"
        );
        assert_eq!(i18n::health_lyrics_share(Pl, 1, 3), "Teksty: 1 z 3 utworów");
        assert_eq!(
            i18n::health_totals(Pl, 3, 7, 3),
            "Albumy: 3 · utwory: 7 · z tekstem: 3"
        );
    }
}
