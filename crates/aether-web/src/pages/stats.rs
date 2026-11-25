//! M10 first statistics slice: profile listening totals and rankings, without analysis-dependent UI.
use crate::api::radio::browser_time_zone;
use crate::api::stats::{self as api, Period, StatsResponse};
use crate::i18n::{self, Msg};
use crate::ui::{Ctx, flag};
use std::{cell::Cell, rc::Rc};
use vertigo::{DomElement, DomNode, DropResource, Value, bind, dom, get_driver, transaction};

const BUTTON: &str = "rounded-lg border border-white/20 px-3 py-2 text-sm text-white hover:bg-white/10 aria-pressed:bg-brand/20 aria-pressed:border-brand";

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

#[derive(Clone)]
struct Page {
    ctx: Ctx,
    period: Value<Period>,
    data: Value<LoadState>,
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
            page.data.set(match response {
                Ok(stats) => LoadState::Ready(Rc::new(stats)),
                Err(error) => LoadState::Error(error.message),
            });
        });
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let page = Page {
        ctx: ctx.clone(),
        period: Value::new(Period::default()),
        data: Value::new(LoadState::Loading),
        generation: Rc::new(Cell::new(0)),
        alive: Rc::new(Cell::new(true)),
    };
    if get_driver().is_browser() {
        get_driver().spawn(bind!(page, async move {
            page.reload(Period::default());
        }));
    }
    let periods: Vec<DomNode> = Period::ALL.into_iter().map(|period| {
        let selected = page.period.map(move |p| p == period);
        let click = bind!(page, |_| page.reload(period));
        dom! { <button type="button" class={BUTTON} aria-pressed={flag(selected)} on_click={click}
            data-stats-period={period.key()}>{ctx.prefs.text(period.label())}</button> }
    }).collect();
    let retry = bind!(page, |_| {
        let period = transaction(|c| page.period.get(c));
        page.reload(period);
    });
    let body = page.data.render_value(bind!(ctx, |state: LoadState| match state {
        LoadState::Loading => dom! { <p role="status" data-stats="loading" class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
        LoadState::Error(message) => dom! { <div class="space-y-3" data-stats="error"><p role="alert" class="text-sm text-danger-light">{message}</p>
            <button type="button" class={BUTTON} on_click={retry.clone()}>{ctx.prefs.text(Msg::Retry)}</button></div> },
        LoadState::Ready(stats) => summary(&ctx, &stats),
    }));
    let root = DomElement::new("div")
        .attr_static("class", "page-shell py-8 space-y-6")
        .attr_static("data-testid", "stats-page");
    root.append_drop_resource(DropResource::new(bind!(page, || page.alive.set(false))));
    root.child(dom! { <header class="space-y-2"><h1 class="text-2xl font-bold text-white">{ctx.prefs.text(Msg::StatsTitle)}</h1>
        <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsIntro)}</p></header> })
        .child(dom! { <div class="flex flex-wrap gap-2" role="group" aria-label={ctx.prefs.text(Msg::StatsPeriod)}>{..periods}</div> })
        .child(body).into()
}

fn metric(ctx: &Ctx, label: Msg, value: String, key: &'static str) -> DomNode {
    dom! { <div class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-2">
        <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(label)}</p>
        <p class="text-2xl font-bold text-white tabular-nums" data-stats={key}>{value}</p>
    </div> }
}

fn summary(ctx: &Ctx, stats: &StatsResponse) -> DomNode {
    let listening = &stats.listening;
    let seconds = listening.estimated_seconds;
    let duration = ctx
        .prefs
        .locale
        .map(move |locale| listening_duration(locale, seconds));
    let artist_rows: Vec<DomNode> = listening.top_artists.iter().take(10).map(|artist| {
        let (name, plays) = (artist.name.clone(), artist.plays.to_string());
        dom! { <li class="flex items-center justify-between gap-3 py-2"><span class="text-sm text-white break-all">{name}</span><span class="text-sm text-[var(--text-muted)] tabular-nums">{plays}</span></li> }
    }).collect();
    let track_rows: Vec<DomNode> = listening.top_tracks.iter().take(10).map(|track| {
        let (title, artist, plays) = (track.title.clone(), track.artist.clone(), track.plays.to_string());
        dom! { <li class="flex items-center justify-between gap-3 py-2"><div class="min-w-0"><p class="text-sm text-white break-all">{title}</p><p class="text-xs text-[var(--text-muted)] break-all">{artist}</p></div><span class="text-sm text-[var(--text-muted)] tabular-nums">{plays}</span></li> }
    }).collect();
    let empty = if listening.plays == 0 {
        dom! { <p role="status" data-stats="empty" class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsEmpty)}</p> }
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! { <div class="space-y-6" data-stats="ready">
        {empty}
        <div class="grid gap-3 sm:grid-cols-2 lg:grid-cols-3">
            {metric(ctx, Msg::StatsPlays, listening.plays.to_string(), "plays")}
            <div class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-2"><p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsEstimatedTime)}</p><p class="text-2xl font-bold text-white" data-stats="duration">{duration}</p></div>
            {metric(ctx, Msg::StatsDistinctTracks, listening.distinct_tracks.to_string(), "tracks")}
            {metric(ctx, Msg::StatsDistinctArtists, listening.distinct_artists.to_string(), "artists")}
            {metric(ctx, Msg::StatsDistinctAlbums, listening.distinct_albums.to_string(), "albums")}
        </div>
        <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsEstimateNote)}</p>
        <div class="grid gap-6 sm:grid-cols-2">
            <section class="rounded-lg border border-white/10 p-4 space-y-3"><h2 class="text-lg font-semibold text-white">{ctx.prefs.text(Msg::StatsTopArtists)}</h2><p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsRankingNote)}</p><ol class="divide-y divide-white/5" data-stats="top-artists">{..artist_rows}</ol></section>
            <section class="rounded-lg border border-white/10 p-4 space-y-3"><h2 class="text-lg font-semibold text-white">{ctx.prefs.text(Msg::StatsTopTracks)}</h2><p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::StatsRankingNote)}</p><ol class="divide-y divide-white/5" data-stats="top-tracks">{..track_rows}</ol></section>
        </div>
    </div> }
}
fn listening_duration(locale: i18n::Locale, seconds: i64) -> String {
    if seconds <= 0 {
        Msg::StatsZeroTime.text(locale).to_owned()
    } else {
        i18n::mix_duration(locale, seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_listening_time_is_zero_not_a_fictional_minute() {
        for locale in [i18n::Locale::En, i18n::Locale::Pl] {
            assert_eq!(listening_duration(locale, 0), "0 min");
            assert_eq!(listening_duration(locale, -1), "0 min");
        }
    }
}
