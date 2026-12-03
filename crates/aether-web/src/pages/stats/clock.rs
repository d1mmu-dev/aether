//! The listening week (upstream `ListeningClock` + `HourPanel`): a 7×24 grid, Monday first, bucketed by the
//! server in the listener's time zone. Hover or focus rewrites the caption; a click (Enter) asks
//! `/stats/hour` what was playing in that hour; Escape or a second click closes it. One cell holds the tab
//! stop and the arrow keys move it. Phones also get the three busiest hours as full-width rows.

use std::cell::Cell;
use std::rc::Rc;

use aether_api_types::stats::{HourDetail, ListeningStats};
use vertigo::{Computed, DomNode, KeyDownEvent, Value, bind, dom, get_driver, transaction};

use crate::api::radio::browser_time_zone;
use crate::i18n::{self, Msg};
use crate::pages::search::encode_query;
use crate::ui::Ctx;

/// Server rows are Sunday-first; the grid reads Monday-first.
pub const ROWS: [usize; 7] = [1, 2, 3, 4, 5, 6, 0];
const HOUR_TICKS: [i32; 4] = [0, 6, 12, 18];

type Cell2 = (usize, usize);

/// Where the ink scale tops out: the 85th percentile of non-empty hours, so one heavy evening cannot push
/// every other cell to black.
pub fn full_ink_at(clock: &[[i64; 24]; 7]) -> i64 {
    let mut lit: Vec<i64> = clock.iter().flatten().copied().filter(|n| *n > 0).collect();
    if lit.is_empty() {
        return 1;
    }
    lit.sort_unstable();
    let at = (lit.len() as f64 * 0.85).floor() as usize;
    lit.get(at).copied().unwrap_or(lit[lit.len() - 1]).max(1)
}

/// A cell's ink on a gentle curve; one listen still gets visible ink.
pub fn cell_ink(n: i64, full: i64) -> String {
    if n == 0 {
        return "rgba(255,255,255,0.06)".to_owned();
    }
    let share = (n as f64 / full as f64).powf(0.72).min(1.0);
    format!(
        "color-mix(in oklab, var(--color-brand) {}%, transparent)",
        (10.0 + 90.0 * share).round() as i64
    )
}

/// The three busiest hours, most plays first (ties keep grid order: Sunday-first rows, then hours).
pub fn busiest(clock: &[[i64; 24]; 7]) -> Vec<(usize, usize, i64)> {
    let mut all: Vec<(usize, usize, i64)> = (0..7)
        .flat_map(|d| (0..24).map(move |h| (d, h)))
        .map(|(d, h)| (d, h, clock[d][h]))
        .filter(|(_, _, n)| *n > 0)
        .collect();
    all.sort_by_key(|c| std::cmp::Reverse(c.2));
    all.truncate(3);
    all
}

/// Arrow keys walk the grid, Home/End jump to the ends of a day; `None` for any other key.
pub fn steer(key: &str, (dow, hour): Cell2) -> Option<Cell2> {
    let row = ROWS.iter().position(|d| *d == dow)?;
    let (r, h) = match key {
        "ArrowLeft" => (row, hour.saturating_sub(1)),
        "ArrowRight" => (row, (hour + 1).min(23)),
        "ArrowUp" => (row.saturating_sub(1), hour),
        "ArrowDown" => ((row + 1).min(6), hour),
        "Home" => (row, 0),
        "End" => (row, 23),
        _ => return None,
    };
    Some((ROWS[r], h))
}

#[derive(Clone, PartialEq)]
enum Detail {
    Loading,
    Ready(Rc<HourDetailSnap>),
    Failed,
}

struct HourDetailSnap(HourDetail);

impl PartialEq for HourDetailSnap {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

pub fn clock(ctx: &Ctx, listening: &ListeningStats, period: &str) -> DomNode {
    let clock = Rc::new(listening.clock);
    let total = listening.plays;
    let peak = listening
        .peak
        .as_ref()
        .map(|p| (p.weekday as usize, p.hour as usize));
    let at: Value<Option<Cell2>> = Value::new(None);
    let open: Value<Option<Cell2>> = Value::new(None);
    let cursor: Value<Cell2> = Value::new((1, 12));
    let detail: Value<Detail> = Value::new(Detail::Loading);
    // The answer carries the cell it was asked for: a slow answer for a closed cell never shows.
    let asked = Rc::new(Cell::new(0_u64));
    let full = full_ink_at(&clock);
    let period = period.to_owned();

    let toggle = {
        let (ctx, clock, open, detail, asked, period) = (
            ctx.clone(),
            clock.clone(),
            open.clone(),
            detail.clone(),
            asked.clone(),
            period.clone(),
        );
        Rc::new(move |cell: Cell2| {
            if clock[cell.0][cell.1] == 0 {
                return;
            }
            let now = transaction(|c| open.get(c));
            let ticket = asked.get() + 1;
            asked.set(ticket);
            if now == Some(cell) {
                open.set(None);
                return;
            }
            open.set(Some(cell));
            detail.set(Detail::Loading);
            let path = format!(
                "/api/stats/hour?dow={}&hour={}&tz={}&period={period}",
                cell.0,
                cell.1,
                encode_query(&browser_time_zone())
            );
            let (ctx, detail, asked) = (ctx.clone(), detail.clone(), asked.clone());
            get_driver().spawn(async move {
                let answer = ctx.client.get::<HourDetail>(&path).await;
                if asked.get() != ticket {
                    return;
                }
                detail.set(match answer {
                    Ok(d) => Detail::Ready(Rc::new(HourDetailSnap(d))),
                    Err(_) => Detail::Failed,
                });
            });
        })
    };

    // Open wins over hover; without either the peak is described.
    let shown = Computed::from(bind!(open, at, |c| open.get(c).or(at.get(c)).or(peak)));

    let rows: Vec<DomNode> = ROWS
        .iter()
        .map(|&dow| {
            let label_class = shown.map(move |s| {
                format!(
                    "text-xs font-semibold text-right transition-colors duration-200 {}",
                    if s.map(|s| s.0) == Some(dow) { "text-[var(--text-primary)]" } else { "text-[var(--text-muted)]" }
                )
            });
            let cells: Vec<DomNode> = (0..24)
                .map(|hour| {
                    let cell = (dow, hour);
                    let n = clock[dow][hour];
                    let label = ctx.prefs.format(move |l| i18n::stats_cell_label(l, dow as i32, hour as i32, n));
                    let pressed = open.map(move |o| (o == Some(cell)).to_string());
                    let tab = cursor.map(move |c| if c == cell { "0" } else { "-1" }.to_owned());
                    let ink = cell_ink(n, full);
                    let style = Computed::from(bind!(open, shown, ink, |c| {
                        let ring = if open.get(c) == Some(cell) {
                            "box-shadow: 0 0 0 2px #fff; z-index: 10;"
                        } else if shown.get(c) == Some(cell) {
                            "box-shadow: inset 0 0 0 1.5px rgba(255,255,255,0.9);"
                        } else {
                            ""
                        };
                        format!("background: {ink}; {ring}")
                    }));
                    let enter = bind!(at, open, || {
                        if transaction(|c| open.get(c)).is_none() {
                            at.set(Some(cell));
                        }
                    });
                    let focus = bind!(at, open, cursor, || {
                        cursor.set(cell);
                        if transaction(|c| open.get(c)).is_none() {
                            at.set(Some(cell));
                        }
                    });
                    let click = bind!(toggle, |_| toggle(cell));
                    let keys = bind!(cursor, open, |e: KeyDownEvent| {
                        if e.key == "Escape" {
                            if transaction(|c| open.get(c)).is_some() {
                                open.set(None);
                                return true;
                            }
                            return false;
                        }
                        let Some(next) = steer(&e.key, cell) else { return false };
                        cursor.set(next);
                        let script = format!(
                            "document.querySelector('[data-cell=\"{}-{}\"]')?.focus()",
                            next.0, next.1
                        );
                        vertigo::js! { window.eval(script) };
                        true
                    });
                    let disabled = (n == 0).to_string();
                    let pointer = if n > 0 { "cursor-pointer" } else { "" };
                    dom! {
                        <button type="button" data-cell={format!("{dow}-{hour}")} data-plays={n.to_string()} tabindex={tab}
                            aria-label={label} aria-pressed={pressed} aria-disabled={disabled} style={style}
                            on_mouse_enter={enter} on_focus={focus} on_click={click} on_key_down={keys}
                            class={format!("touch-exempt relative h-6 sm:h-7 rounded-[2px] transition-[box-shadow] duration-150 focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-white/70 {pointer}")}></button>
                    }
                })
                .collect();
            dom! {
                <div class="grid grid-cols-[2.5rem_minmax(0,1fr)] items-center gap-3">
                    <span class={label_class}>{ctx.prefs.format(move |l| i18n::stats_weekday_short(l, dow as i32).to_owned())}</span>
                    <div class="grid grid-cols-[repeat(24,minmax(0,1fr))] gap-[3px]">{..cells}</div>
                </div>
            }
        })
        .collect();
    let ticks: Vec<DomNode> = (0..24)
        .map(|hour| {
            let text = if HOUR_TICKS.contains(&hour) {
                ctx.prefs.format(move |l| i18n::stats_hour(l, hour))
            } else {
                ctx.prefs.format(|_| String::new())
            };
            dom! { <span class="text-xs text-[var(--text-muted)] leading-none whitespace-nowrap">{text}</span> }
        })
        .collect();
    let leave = bind!(at, || at.set(None));

    let busiest_rows: Vec<DomNode> = busiest(&clock)
        .into_iter()
        .map(|(dow, hour, n)| {
            let cell = (dow, hour);
            let pressed = open.map(move |o| (o == Some(cell)).to_string());
            let click = bind!(toggle, |_| toggle(cell));
            dom! {
                <button type="button" data-busiest={format!("{dow}-{hour}")} aria-pressed={pressed} on_click={click}
                    class="h-11 px-3 -mx-3 rounded-lg flex items-baseline justify-between gap-4 text-left transition-colors aria-pressed:bg-white/[0.07] active:bg-white/[0.04]">
                    <span class="text-sm text-[var(--text-primary)]">{ctx.prefs.format(move |l| i18n::stats_when(l, dow as i32, hour as i32))}</span>
                    <span class="text-xs text-[var(--text-muted)] shrink-0">{ctx.prefs.format(move |l| i18n::stats_plays(l, n))}</span>
                </button>
            }
        })
        .collect();

    let caption = Computed::from(bind!(ctx, shown, open, clock, |c| {
        let locale = ctx.prefs.locale.get(c);
        let Some((d, h)) = shown.get(c) else {
            return (String::new(), String::new());
        };
        let opened = open.get(c).is_some();
        (
            i18n::stats_when(locale, d as i32, h as i32),
            i18n::stats_clock_caption(locale, clock[d][h], total, peak == Some((d, h)), opened),
        )
    }));
    let caption_class = open.map(|o| {
        format!(
            "min-h-[3.5rem] flex flex-col gap-1 {}",
            if o.is_some() { "" } else { "max-sm:hidden" }
        )
    });
    let panel = Computed::from(bind!(open, detail, |c| (
        open.get(c).is_some(),
        detail.get(c)
    )))
    .render_value(bind!(ctx, |(opened, detail): (bool, Detail)| {
        if !opened {
            return dom! { <span class="hidden" /> };
        }
        match detail {
            Detail::Loading => dom! {
                <div class="pt-1 flex flex-col gap-2" aria-busy="true" data-stats="hour-loading">
                    <div class="h-3 w-3/5 rounded bg-white/[0.04] animate-pulse"></div>
                    <div class="h-3 w-1/2 rounded bg-white/[0.04] animate-pulse"></div>
                    <div class="h-3 w-2/5 rounded bg-white/[0.04] animate-pulse"></div>
                </div>
            },
            Detail::Failed => dom! { <span class="hidden" /> },
            Detail::Ready(d) if d.0.listens == 0 => dom! { <span class="hidden" /> },
            Detail::Ready(d) => hour_panel(&ctx, &d.0),
        }
    }));
    dom! {
        <figure class="m-0 flex flex-col gap-6" data-stats="clock">
            <div role="grid" aria-label={ctx.prefs.text(Msg::StatsClockGrid)} class="flex flex-col gap-[3px]" on_mouse_leave={leave}>
                {..rows}
                <div class="grid grid-cols-[2.5rem_minmax(0,1fr)] gap-3 mt-2.5">
                    <span></span>
                    <div class="grid grid-cols-[repeat(24,minmax(0,1fr))] gap-[3px]">{..ticks}</div>
                </div>
            </div>
            <div class="sm:hidden flex flex-col gap-1 -mt-1" data-stats="busiest-hours">
                <h3 class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)] mb-1">{ctx.prefs.text(Msg::StatsBusiestHours)}</h3>
                {..busiest_rows}
            </div>
            <figcaption class="flex flex-col gap-4">
                <div class={caption_class} aria-hidden="true" data-stats="clock-caption">
                    <p class="font-semibold tabular-nums text-xl leading-tight text-[var(--text-primary)]">{caption.map(|c| c.0)}</p>
                    <p class="text-xs text-[var(--text-muted)]">{caption.map(|c| c.1)}</p>
                </div>
                {panel}
            </figcaption>
        </figure>
    }
}

/// What was playing in one hour: tracks and artists side by side.
fn hour_panel(ctx: &Ctx, d: &HourDetail) -> DomNode {
    let tracks: Vec<DomNode> = d
        .tracks
        .iter()
        .map(|t| {
            let (title, artist, n) = (t.title.clone(), t.artist.clone(), t.listens);
            dom! {
                <li class="flex items-baseline justify-between gap-4" data-stats="hour-track">
                    <span class="min-w-0">
                        <span class="block truncate text-sm text-[var(--text-primary)]">{title}</span>
                        <span class="block truncate text-xs text-[var(--text-muted)]">{artist}</span>
                    </span>
                    <span class="text-xs tabular-nums text-[var(--text-secondary)] shrink-0">{ctx.prefs.format(move |l| i18n::grouped(l, n))}</span>
                </li>
            }
        })
        .collect();
    let artists: Vec<DomNode> = d
        .artists
        .iter()
        .map(|a| {
            let (name, n) = (a.name.clone(), a.listens);
            dom! {
                <li class="flex items-baseline justify-between gap-4" data-stats="hour-artist">
                    <span class="truncate text-sm text-[var(--text-primary)]">{name}</span>
                    <span class="text-xs tabular-nums text-[var(--text-secondary)] shrink-0">{ctx.prefs.format(move |l| i18n::grouped(l, n))}</span>
                </li>
            }
        })
        .collect();
    dom! {
        <div class="pt-1 grid gap-x-14 gap-y-7 sm:grid-cols-[minmax(0,1.4fr)_minmax(0,1fr)] animate-rise" data-stats="hour-panel">
            <div class="flex flex-col gap-3">
                <h3 class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">{ctx.prefs.text(Msg::StatsListTracks)}</h3>
                <ol class="flex flex-col gap-2.5">{..tracks}</ol>
            </div>
            <div class="flex flex-col gap-3">
                <h3 class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]">{ctx.prefs.text(Msg::StatsListArtists)}</h3>
                <ul class="flex flex-col gap-2.5">{..artists}</ul>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(cells: &[(usize, usize, i64)]) -> [[i64; 24]; 7] {
        let mut g = [[0; 24]; 7];
        for &(d, h, n) in cells {
            g[d][h] = n;
        }
        g
    }

    #[test]
    fn ink_tops_out_at_the_85th_percentile_and_one_play_shows() {
        let g = grid(&[(1, 8, 11), (1, 9, 2), (2, 9, 1), (3, 9, 1), (4, 9, 1)]);
        assert_eq!(full_ink_at(&g), 11);
        let g = grid(
            &(0..20)
                .map(|h| (1, h, 1))
                .chain([(2, 1, 50)])
                .collect::<Vec<_>>(),
        );
        assert_eq!(full_ink_at(&g), 1, "one heavy hour does not dim the rest");
        assert_eq!(full_ink_at(&[[0; 24]; 7]), 1);
        assert!(
            cell_ink(1, 11).contains("var(--color-brand) 2"),
            "{}",
            cell_ink(1, 11)
        );
        assert!(cell_ink(11, 11).ends_with("100%, transparent)"));
        assert!(cell_ink(0, 11).starts_with("rgba"));
    }

    #[test]
    fn busiest_keeps_three_by_plays() {
        let g = grid(&[(1, 8, 11), (3, 20, 4), (0, 1, 2), (5, 5, 1)]);
        assert_eq!(busiest(&g), [(1, 8, 11), (3, 20, 4), (0, 1, 2)]);
    }

    #[test]
    fn arrows_walk_monday_first_rows_and_stop_at_edges() {
        assert_eq!(
            steer("ArrowUp", (1, 5)),
            Some((1, 5)),
            "Monday is the top row"
        );
        assert_eq!(
            steer("ArrowDown", (6, 5)),
            Some((0, 5)),
            "Saturday is followed by Sunday"
        );
        assert_eq!(steer("ArrowDown", (0, 5)), Some((0, 5)));
        assert_eq!(steer("ArrowLeft", (2, 0)), Some((2, 0)));
        assert_eq!(steer("End", (2, 3)), Some((2, 23)));
        assert_eq!(steer("Enter", (2, 3)), None);
    }
}
