//! `/stats` (upstream `app/stats/page.tsx`): the listener, then the library, one chapter at a time. One period
//! for the whole page; music time is an estimate that says "about".
//!
//! Chapters are tabs (`#overview`, `#played`, …, the URL hash names the open one; digit keys jump). Only the
//! open chapter is mounted. Analysis-dependent chapters (brightness & energy, keys, energy by hour, library vs
//! played) wait for M-STATS S2 and do not appear while the server sends nothing for them.

mod clock;
mod false_starts;
mod figures;

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::stats::{ListeningStats, PlayableTrack, StatsResponse, TracksResponse};
use vertigo::router::Router;
use vertigo::{
    Computed, DomElement, DomNode, DropResource, KeyDownEvent, Value, bind, dom, get_driver,
    transaction,
};

use crate::api::radio::browser_time_zone;
use crate::api::stats::{self as api, Period};
use crate::i18n::{self, Msg};
use crate::icons::icon;
use crate::route::Route;
use crate::ui::{Ctx, flag};
use aether_api_types::playback_state::{QueueAlbum, QueueArtist, QueueItem};

/// A reply as a snapshot: compared by identity (shared DTOs carry no presentation-only equality).
#[derive(Clone)]
struct Snap(Rc<StatsResponse>);

impl PartialEq for Snap {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

#[derive(Clone)]
enum LoadState {
    Loading,
    Ready(Rc<StatsResponse>),
    Error(String),
}

// Shared DTOs need no presentation-only equality derives: each reply is a new snapshot.
impl PartialEq for LoadState {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Loading, Self::Loading) => true,
            (Self::Ready(a), Self::Ready(b)) => Rc::ptr_eq(a, b),
            (Self::Error(a), Self::Error(b)) => a == b,
            _ => false,
        }
    }
}

/// The page's chapters, in upstream order (the ones this slice shows).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Chapter {
    #[default]
    Overview,
    Played,
    Rhythm,
    Unplayed,
    Other,
    Cleanup,
}

impl Chapter {
    pub fn id(self) -> &'static str {
        match self {
            Chapter::Overview => "overview",
            Chapter::Played => "played",
            Chapter::Rhythm => "rhythm",
            Chapter::Unplayed => "unplayed",
            Chapter::Other => "also",
            Chapter::Cleanup => "false-starts",
        }
    }

    fn label(self) -> Msg {
        match self {
            Chapter::Overview => Msg::StatsChapterOverview,
            Chapter::Played => Msg::StatsChapterPlayed,
            Chapter::Rhythm => Msg::StatsChapterRhythm,
            Chapter::Unplayed => Msg::StatsChapterUnplayed,
            Chapter::Other => Msg::StatsChapterOther,
            Chapter::Cleanup => Msg::StatsChapterCleanup,
        }
    }

    /// The chapters a reply has: the listening ones only with plays in the period.
    pub fn shown(has_plays: bool, has_peak: bool) -> Vec<Chapter> {
        let mut all = vec![Chapter::Overview];
        if has_plays {
            all.push(Chapter::Played);
            // "By hour" also needs the busiest hour.
            if has_peak {
                all.push(Chapter::Rhythm);
            }
        }
        all.extend([Chapter::Unplayed, Chapter::Other, Chapter::Cleanup]);
        all
    }

    /// The open chapter: the one asked for if this reply has it, else the first (upstream falls back when a
    /// period change removes a chapter).
    pub fn pick(wanted: Chapter, has_plays: bool, has_peak: bool) -> Chapter {
        if Chapter::shown(has_plays, has_peak).contains(&wanted) {
            wanted
        } else {
            Chapter::Overview
        }
    }
}

impl From<String> for Chapter {
    fn from(hash: String) -> Self {
        let hash = hash.trim_start_matches('#');
        [
            Chapter::Played,
            Chapter::Rhythm,
            Chapter::Unplayed,
            Chapter::Other,
            Chapter::Cleanup,
        ]
        .into_iter()
        .find(|c| c.id() == hash)
        .unwrap_or_default()
    }
}

impl std::fmt::Display for Chapter {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id())
    }
}

#[derive(Clone)]
struct Page {
    ctx: Ctx,
    period: Value<Period>,
    data: Value<LoadState>,
    /// The last reply, kept on screen while another period loads or after it fails.
    shown: Value<Option<Snap>>,
    /// A period switch failed: the figures on screen are the previous period's.
    switch_failed: Value<bool>,
    generation: Rc<Cell<u64>>,
    alive: Rc<Cell<bool>>,
}

impl Page {
    fn reload(&self, period: Period) {
        if !self.alive.get() {
            return;
        }
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.period.set(period);
        self.data.set(LoadState::Loading);
        let page = self.clone();
        get_driver().spawn(async move {
            let response = api::read(&page.ctx.client, period, &browser_time_zone()).await;
            if !page.alive.get() || page.generation.get() != generation {
                return;
            }
            match response {
                Ok(stats) => {
                    let stats = Rc::new(stats);
                    page.shown.set(Some(Snap(stats.clone())));
                    page.switch_failed.set(false);
                    page.data.set(LoadState::Ready(stats));
                }
                Err(error) => {
                    let had = transaction(|c| page.shown.get(c)).is_some();
                    page.switch_failed.set(had);
                    page.data.set(LoadState::Error(error.message));
                }
            }
        });
    }
}

const TAB: &str = "shrink-0 whitespace-nowrap border-b-[1.5px] py-2.5 text-sm transition-colors rounded-t focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-white/60 border-transparent text-[var(--text-muted)] hover:text-[var(--text-secondary)] aria-selected:border-brand aria-selected:text-[var(--text-primary)]";
const PERIOD: &str = "whitespace-nowrap py-1 text-sm border-b-[1.5px] transition-colors focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/60 border-transparent text-[var(--text-muted)] hover:text-[var(--text-secondary)] aria-pressed:text-[var(--text-primary)] aria-pressed:border-brand";

pub fn render(ctx: &Ctx) -> DomNode {
    let page = Page {
        ctx: ctx.clone(),
        period: Value::new(Period::All),
        data: Value::new(LoadState::Loading),
        shown: Value::new(None),
        switch_failed: Value::new(false),
        generation: Rc::new(Cell::new(0)),
        alive: Rc::new(Cell::new(true)),
    };
    if get_driver().is_browser() {
        get_driver().spawn(bind!(page, async move {
            page.reload(Period::All);
        }));
    }
    let wanted = Router::<Chapter>::new_hash_router();

    let periods: Vec<DomNode> = Period::ALL
        .into_iter()
        .map(|period| {
            // After a failed switch the control shows the period whose figures are on screen.
            let pressed = Computed::from(bind!(page, |c| {
                let on_screen = page.shown.get(c).map(|s| s.0.period.clone());
                match (page.switch_failed.get(c), on_screen) {
                    (true, Some(p)) => p == period.key(),
                    _ => page.period.get(c) == period,
                }
            }));
            let click = bind!(page, |_| page.reload(period));
            dom! {
                <button type="button" class={PERIOD} aria-pressed={pressed.map(|p| p.to_string())} on_click={click}
                    data-stats-period={period.key()}>{ctx.prefs.text(period.label())}</button>
            }
        })
        .collect();
    let busy = page.data.map(|d| matches!(d, LoadState::Loading));
    let since = Computed::from(bind!(ctx, page, |c| {
        let stats = page.shown.get(c)?.0;
        if stats.period != "all" || stats.listening.plays == 0 {
            return None;
        }
        i18n::stats_since(
            ctx.prefs.locale.get(c),
            stats.listening.first_play.as_deref()?,
        )
    }))
    .map(|s| s.unwrap_or_default());
    let status = page.switch_failed.render_value(bind!(ctx, |failed| if failed {
        dom! { <p role="status" data-stats="switch-failed" class="text-xs text-[var(--text-secondary)] pb-2">{ctx.prefs.text(Msg::StatsCouldNotSwitch)}</p> }
    } else {
        dom! { <span class="hidden" /> }
    }));

    let retry = bind!(page, |_| {
        let period = transaction(|c| page.period.get(c));
        page.reload(period);
    });
    // First load: a placeholder; a failure without figures: the message and a retry. Later loads keep the
    // figures on screen.
    let body = Computed::from(bind!(page, |c| (page.shown.get(c), page.data.get(c)))).render_value(bind!(
        ctx, page, wanted, retry, |(shown, state): (Option<Snap>, LoadState)| match (shown, state) {
            (Some(Snap(stats)), _) => chapters(&ctx, &page, &stats, &wanted),
            (None, LoadState::Error(message)) => dom! {
                <div class="flex flex-col items-start gap-3 pt-10" data-stats="error">
                    <h1 class="text-2xl font-light text-[var(--text-primary)]">{ctx.prefs.text(Msg::StatsLoadFailed)}</h1>
                    <p role="alert" class="text-sm text-danger-light">{message}</p>
                    <button type="button" class="rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10" on_click={retry.clone()}>{ctx.prefs.text(Msg::TryAgain)}</button>
                </div>
            },
            (None, _) => dom! {
                <div class="flex flex-col gap-6 pt-6" data-stats="loading" role="status" aria-busy="true" aria-label={ctx.prefs.text(Msg::Loading)}>
                    <div class="h-12 w-80 max-w-full rounded bg-white/[0.04] animate-pulse"></div>
                    <div class="grid grid-cols-2 gap-6 sm:grid-cols-4">
                        <div class="h-8 w-20 rounded bg-white/[0.04] animate-pulse"></div>
                        <div class="h-8 w-20 rounded bg-white/[0.04] animate-pulse"></div>
                        <div class="h-8 w-20 rounded bg-white/[0.04] animate-pulse"></div>
                        <div class="h-8 w-20 rounded bg-white/[0.04] animate-pulse"></div>
                    </div>
                </div>
            },
        }
    ));

    let root = DomElement::new("div")
        .attr_static("class", "page-shell relative flex flex-col pt-6 page-end")
        .attr_static("data-testid", "stats-page");
    root.append_drop_resource(DropResource::new(bind!(page, || page.alive.set(false))));
    root.child(dom! {
        <div class="flex flex-wrap items-baseline justify-end gap-x-6 gap-y-2 pb-3">
            <p class="text-xs text-[var(--text-muted)] hidden sm:block" data-stats="since">{since}</p>
            <div role="group" aria-label={ctx.prefs.text(Msg::StatsPeriod)} aria-busy={busy.map(|b| b.to_string())}
                class="flex items-baseline gap-4">{..periods}</div>
        </div>
    })
    .child(status)
    .child(body)
    .into()
}

/// The tab row and the open chapter.
fn chapters(
    ctx: &Ctx,
    page: &Page,
    stats: &Rc<StatsResponse>,
    wanted: &Router<Chapter>,
) -> DomNode {
    let has_plays = stats.listening.plays > 0;
    let has_peak = stats.listening.peak.is_some();
    let list = Chapter::shown(has_plays, has_peak);
    let open = wanted
        .route
        .map(move |w| Chapter::pick(w, has_plays, has_peak));
    let tabs: Vec<DomNode> = list
        .iter()
        .map(|&chapter| {
            let selected = open.map(move |o| (o == chapter).to_string());
            let tab_index = open.map(move |o| if o == chapter { "0" } else { "-1" }.to_owned());
            let go = bind!(wanted, |_| wanted.set(chapter));
            dom! {
                <button type="button" role="tab" id={format!("tab-{}", chapter.id())} data-chapter={chapter.id()}
                    aria-controls={format!("panel-{}", chapter.id())} aria-selected={selected} tabindex={tab_index}
                    class={TAB} on_click={go}>{ctx.prefs.text(chapter.label())}</button>
            }
        })
        .collect();
    // Arrow keys move along the tabs; digit keys jump (upstream `tabListKeyDown` + `Shortcuts`).
    let keys = {
        let (list, wanted, open) = (list.clone(), wanted.clone(), open.clone());
        move |e: KeyDownEvent| {
            let now = transaction(|c| open.get(c));
            let at = list.iter().position(|c| *c == now).unwrap_or(0);
            let next = match e.key.as_str() {
                "ArrowRight" => Some((at + 1) % list.len()),
                "ArrowLeft" => Some((at + list.len() - 1) % list.len()),
                "Home" => Some(0),
                "End" => Some(list.len() - 1),
                k => k
                    .parse::<usize>()
                    .ok()
                    .filter(|n| (1..=list.len()).contains(n))
                    .map(|n| n - 1),
            };
            match next {
                Some(i) => {
                    wanted.set(list[i]);
                    true
                }
                None => false,
            }
        }
    };
    let panel = open.render_value(bind!(ctx, page, stats, |chapter: Chapter| {
        // On a phone the row is wider than the screen: show the open tab.
        crate::ui::bridge_after_paint(
            "centerInRow",
            vec![crate::ui::js(format!("tab-{}", chapter.id()))],
        );
        let content = match chapter {
            Chapter::Overview => figures::overview(&ctx, &stats),
            Chapter::Played => top_lists(&ctx, &stats.listening, &stats.period),
            Chapter::Rhythm => rhythm(&ctx, &stats),
            Chapter::Unplayed => figures::unplayed(&ctx, &stats),
            Chapter::Other => figures::other(&ctx, &stats),
            Chapter::Cleanup => false_starts::false_starts(&ctx),
        };
        let _ = &page;
        dom! {
            <section role="tabpanel" id={format!("panel-{}", chapter.id())} aria-labelledby={format!("tab-{}", chapter.id())}
                data-stats="ready" data-chapter-panel={chapter.id()} class="pt-6 animate-rise">
                {content}
            </section>
        }
    }));
    dom! {
        <div class="flex min-h-0 flex-1 flex-col">
            <div role="tablist" aria-label={ctx.prefs.text(Msg::StatsSections)} on_key_down={keys}
                class="-mb-px flex min-w-0 gap-5 overflow-x-auto scrollbar-hide border-b border-white/[0.08] sm:gap-6">
                {..tabs}
            </div>
            {panel}
        </div>
    }
}

/// "Busiest hour: …" over the listening clock (upstream `rhythm` chapter).
fn rhythm(ctx: &Ctx, stats: &StatsResponse) -> DomNode {
    let claim = match &stats.listening.peak {
        Some(p) => {
            let (d, h) = (p.weekday, p.hour);
            ctx.prefs.format(move |l| i18n::stats_busiest(l, d, h))
        }
        None => ctx.prefs.format(|_| String::new()),
    };
    dom! {
        <div class="flex flex-col gap-8">
            <div class="flex flex-wrap items-baseline justify-between gap-x-10 gap-y-2 border-b border-white/[0.08] pb-4">
                <h2 class="text-2xl md:text-3xl leading-[1.2] font-light tracking-[-0.02em] text-[var(--text-primary)]" data-stats="busiest">{claim}</h2>
                <p class="text-sm text-[var(--text-secondary)] max-w-[42ch] lg:text-right">{ctx.prefs.text(Msg::StatsClockNote)}</p>
            </div>
            {clock::clock(ctx, &stats.listening, &stats.period)}
        </div>
    }
}

/// Upstream `TopLists`: artists go to their page, a track plays the period's top list from its row.
fn top_lists(ctx: &Ctx, listening: &ListeningStats, period: &str) -> DomNode {
    let busy: Value<Option<String>> = Value::new(None);
    let count = listening.top_tracks.len();
    let row = |i: usize, primary: String, secondary: Option<String>, plays: i64| {
        let weight = if i == 0 {
            "font-semibold"
        } else {
            "font-normal"
        };
        let secondary = match secondary {
            Some(s) => {
                dom! { <span class="block truncate text-xs text-[var(--text-muted)]">{s}</span> }
            }
            None => dom! { <span class="hidden" /> },
        };
        let plays = ctx.prefs.format(move |l| i18n::grouped(l, plays));
        (
            dom! {
                <span class="min-w-0 flex items-baseline gap-3">
                    <span class="text-xs text-[var(--text-muted)] w-4 shrink-0 text-right tabular-nums">{(i + 1).to_string()}</span>
                    <span class="min-w-0">
                        <span class={format!("block truncate text-sm leading-tight text-[var(--text-primary)] {weight}")}>{primary}</span>
                        {secondary}
                    </span>
                </span>
            },
            plays,
        )
    };
    const ROW: &str = "group w-full flex items-center justify-between gap-4 rounded px-2 -mx-2 py-1.5 text-left transition-colors hover:bg-white/[0.05] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/60";
    let artists: Vec<DomNode> = listening
        .top_artists
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let (inner, plays) = row(i, a.name.clone(), None, a.plays);
            let figure = dom! { <span class="text-xs tabular-nums text-[var(--text-secondary)] shrink-0">{plays}</span> };
            // A removed artist has no page (upstream `gone:` keys): the row is not a link.
            if a.id.is_empty() {
                dom! { <li><span class={ROW.replace("hover:bg-white/[0.05]", "")}>{inner}{figure}</span></li> }
            } else {
                let href = Route::Artist { id: a.id.clone() }.to_string();
                dom! { <li><a class={ROW} href={href}>{inner}{figure}</a></li> }
            }
        })
        .collect();
    let tracks: Vec<DomNode> = listening
        .top_tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let (inner, plays) = row(i, t.title.clone(), Some(t.artist.clone()), t.plays);
            let key = t.id.clone();
            let label = {
                let title = t.title.clone();
                ctx.prefs.format(move |l| i18n::play_named(l, &title))
            };
            let pending = busy.map({
                let key = key.clone();
                move |b| b.as_deref() == Some(key.as_str())
            });
            let query = format!("of=top&limit={count}&period={period}");
            let play = bind!(ctx, busy, key, query, |_| play_slice(&ctx, &busy, &key, &query, i));
            dom! {
                <li>
                    <button type="button" data-testid="stats-top-track" aria-label={label} on_click={play}
                        disabled={flag(pending.clone())} class={format!("{ROW} disabled:opacity-60")}>
                        {inner}
                        <span class="flex items-center gap-2 shrink-0">
                            {icon("play", "w-3.5 h-3.5 text-[var(--text-muted)] opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100 transition-opacity")}
                            <span class="text-xs tabular-nums text-[var(--text-secondary)]">{plays}</span>
                        </span>
                    </button>
                </li>
            }
        })
        .collect();
    dom! {
        <div class="grid gap-10 sm:grid-cols-2 sm:gap-x-16" data-stats="top-lists">
            <div class="flex flex-col gap-3">
                <h3 class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">{ctx.prefs.text(Msg::StatsListArtists)}</h3>
                <ol class="flex flex-col gap-0.5" data-stats="top-artists">{..artists}</ol>
            </div>
            <div class="flex flex-col gap-3">
                <h3 class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">{ctx.prefs.text(Msg::StatsListTracks)}</h3>
                <ol class="flex flex-col gap-0.5" data-stats="top-tracks">{..tracks}</ol>
            </div>
        </div>
    }
}

/// Upstream `usePlaySlice`: asks `/stats/tracks` for the tracks behind a figure and plays them from `start`.
/// `token` marks the busy control; a failed or empty answer just ends the busy state.
pub(super) fn play_slice(
    ctx: &Ctx,
    busy: &Value<Option<String>>,
    token: &str,
    query: &str,
    start: usize,
) {
    if transaction(|c| busy.get(c)).is_some() {
        return;
    }
    busy.set(Some(token.to_owned()));
    let (ctx, busy, path) = (
        ctx.clone(),
        busy.clone(),
        format!("/api/stats/tracks?{query}"),
    );
    get_driver().spawn(async move {
        if let Ok(reply) = ctx.client.get::<TracksResponse>(&path).await {
            let items: Vec<QueueItem> = reply.tracks.iter().map(queue_item).collect();
            if !items.is_empty() {
                let start = start.min(items.len() - 1);
                ctx.player.play_queue(items, start);
            }
        }
        busy.set(None);
    });
}

fn queue_item(t: &PlayableTrack) -> QueueItem {
    QueueItem {
        id: t.id.clone(),
        title: t.title.clone(),
        duration: f64::from(t.duration),
        artist: Some(QueueArtist {
            id: t.artist.id.clone(),
            name: t.artist.name.clone(),
        }),
        album: Some(QueueAlbum {
            id: t.album.id.clone(),
            title: t.album.title.clone(),
            cover_art: t.album.cover_art.clone().filter(|c| !c.is_empty()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chapters_follow_the_plays_and_the_hash() {
        assert_eq!(
            Chapter::shown(false, false),
            [
                Chapter::Overview,
                Chapter::Unplayed,
                Chapter::Other,
                Chapter::Cleanup
            ]
        );
        assert_eq!(
            Chapter::shown(true, true),
            [
                Chapter::Overview,
                Chapter::Played,
                Chapter::Rhythm,
                Chapter::Unplayed,
                Chapter::Other,
                Chapter::Cleanup
            ]
        );
        assert!(!Chapter::shown(true, false).contains(&Chapter::Rhythm));
        assert_eq!(Chapter::from("#played".to_owned()), Chapter::Played);
        assert_eq!(Chapter::from("also".to_owned()), Chapter::Other);
        assert_eq!(Chapter::from("#false-starts".to_owned()), Chapter::Cleanup);
        assert_eq!(Chapter::from("nonsense".to_owned()), Chapter::Overview);
        // A period without plays has no "most played": the page falls back to the overview.
        assert_eq!(
            Chapter::pick(Chapter::Played, false, false),
            Chapter::Overview
        );
        assert_eq!(
            Chapter::pick(Chapter::Rhythm, true, false),
            Chapter::Overview
        );
        assert_eq!(
            Chapter::pick(Chapter::Unplayed, false, false),
            Chapter::Unplayed
        );
    }
}
