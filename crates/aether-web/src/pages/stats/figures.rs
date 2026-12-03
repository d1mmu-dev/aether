//! The stats chapters that read the `/stats` reply only: Overview, Unplayed (coverage, decades) and Other
//! stats (play sources, podcasts & audiobooks). Upstream `Overview`, `NoPlays`, `Coverage`, `Decades`,
//! `SourceSplit`, `SpokenWord`.

use std::rc::Rc;

use aether_api_types::stats::{Decade, StatsResponse};
use vertigo::{DomNode, Value, bind, dom};

use super::play_slice;
use crate::i18n::{self, Locale, Msg};
use crate::icons::icon;
use crate::ui::{Ctx, flag};

const FIGURE: &str = "font-semibold tabular-nums tracking-tight text-[var(--text-primary)]";
const LABEL: &str = "text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)]";
const META: &str = "text-xs text-[var(--text-muted)]";
const BUTTON: &str = "inline-flex items-center gap-2 rounded-full bg-white/[0.06] px-4 min-h-10 text-sm text-[var(--text-primary)] hover:bg-white/10 disabled:opacity-60";

/// Upstream `percent`: rounded, 0 for an empty whole.
pub fn percent(part: i64, whole: i64) -> i64 {
    if whole <= 0 {
        return 0;
    }
    ((part as f64 / whole as f64) * 100.0).round() as i64
}

fn reading(
    value: vertigo::Computed<String>,
    label: vertigo::Computed<String>,
    key: &'static str,
) -> DomNode {
    dom! {
        <div class="flex flex-col gap-2">
            <dd class={format!("{FIGURE} text-3xl md:text-4xl")} data-stats={key}>{value}</dd>
            <dt class="text-sm text-[var(--text-secondary)] leading-snug">{label}</dt>
        </div>
    }
}

/// One sentence, the four counts, the facts and the "play these" button (upstream `Overview` / `NoPlays`).
pub fn overview(ctx: &Ctx, stats: &Rc<StatsResponse>) -> DomNode {
    let (l, shelf, sig) = (&stats.listening, &stats.shelf, &stats.signature);
    let period = stats.period.clone();
    if l.plays == 0 {
        let (title, line) = if period == "all" {
            (Msg::StatsNoPlaysYet, Msg::StatsPlayCounts)
        } else {
            (Msg::StatsNoPlaysPeriod, Msg::StatsTryLonger)
        };
        return dom! {
            <div class="flex flex-col gap-4" data-stats="empty">
                <h1 class="text-4xl md:text-6xl leading-[1.02] font-light tracking-[-0.03em] text-[var(--text-primary)]">{ctx.prefs.text(title)}</h1>
                <p class="text-sm leading-relaxed max-w-[48ch] text-[var(--text-secondary)]">{ctx.prefs.text(line)}</p>
            </div>
        };
    }
    let seconds = l.estimated_seconds;
    let headline = {
        let period = period.clone();
        ctx.prefs
            .format(move |loc| i18n::stats_headline(loc, seconds, &period))
    };
    let num = |n: i64| ctx.prefs.format(move |loc| i18n::grouped(loc, n));
    let heard = percent(shelf.tracks.heard, shelf.tracks.total);
    let heard_label = ctx.prefs.text(if period == "all" {
        Msg::StatsReadingHeard
    } else {
        Msg::StatsReadingHeardAllTime
    });

    // value, note
    let mut facts: Vec<(vertigo::Computed<String>, vertigo::Computed<String>)> = Vec::new();
    if let Some(peak) = &l.peak {
        let (d, h) = (peak.weekday, peak.hour);
        facts.push((
            ctx.prefs.format(move |loc| i18n::stats_when(loc, d, h)),
            ctx.prefs.text(Msg::StatsBusiestHour),
        ));
    }
    if let Some(c) = &sig.concentration {
        let n = c.for_half;
        facts.push((
            ctx.prefs.format(move |loc| i18n::stats_half_value(loc, n)),
            ctx.prefs.format(move |loc| i18n::stats_half_note(loc, n)),
        ));
    }
    if let Some(habit) = &sig.album_habit {
        let p = habit.in_order_pct.round() as i64;
        facts.push((
            ctx.prefs.format(move |_| format!("{p}%")),
            ctx.prefs.text(Msg::StatsInAlbumOrder),
        ));
    }
    if let Some(era) = &sig.era {
        let y = era.median_year;
        facts.push((
            ctx.prefs.format(move |_| y.to_string()),
            ctx.prefs.text(Msg::StatsMedianYear),
        ));
    }
    let facts: Vec<DomNode> = facts
        .into_iter()
        .map(|(value, note)| dom! {
            <div class="flex flex-wrap items-baseline gap-x-3 gap-y-0.5 border-b border-white/[0.05] py-2.5 last:border-0" data-stats="fact">
                <dt class={format!("{FIGURE} text-xl leading-tight")}>{value}</dt>
                <dd class="text-sm text-[var(--text-secondary)]">{note}</dd>
            </div>
        })
        .collect();
    let core = match &sig.concentration {
        Some(c) => {
            let busy: Value<Option<String>> = Value::new(None);
            let n = c.for_half;
            let label = ctx.prefs.format(move |loc| i18n::stats_play_core(loc, n));
            let pending = busy.map(|b| b.is_some());
            let play = bind!(ctx, busy, period, |_| play_slice(
                &ctx,
                &busy,
                "core",
                &format!("of=core&limit={}&period={period}", n.min(100)),
                0
            ));
            dom! {
                <button type="button" data-testid="stats-play-core" class={format!("{BUTTON} self-start")} disabled={flag(pending)} on_click={play}>
                    {icon("play", "w-3.5 h-3.5")}
                    {label}
                </button>
            }
        }
        None => dom! { <span class="hidden" /> },
    };
    dom! {
        <div class="flex flex-col gap-10 lg:max-w-[48rem]" data-stats="overview">
            <h1 class="text-4xl md:text-6xl leading-[1.02] font-light tracking-[-0.03em] text-[var(--text-primary)] text-balance" data-stats="duration">{headline}</h1>
            <dl class="grid grid-cols-2 min-[480px]:grid-cols-[repeat(auto-fit,minmax(7rem,1fr))] gap-x-4 gap-y-6 sm:gap-x-8">
                {reading(num(l.plays), ctx.prefs.text(Msg::StatsReadingPlays), "plays")}
                {reading(num(l.distinct_artists), ctx.prefs.text(Msg::StatsReadingArtists), "artists")}
                {reading(num(l.distinct_albums), ctx.prefs.text(Msg::StatsReadingAlbums), "albums")}
                {reading(ctx.prefs.format(move |_| format!("{heard}%")), heard_label, "heard")}
            </dl>
            <div class="flex flex-col gap-5">
                <dl class="flex flex-col">{..facts}</dl>
                {core}
            </div>
        </div>
    }
}

/// "N tracks never played": coverage figures, the shuffle button and the decades (upstream `unplayed` chapter).
pub fn unplayed(ctx: &Ctx, stats: &Rc<StatsResponse>) -> DomNode {
    let shelf = &stats.shelf;
    let never = shelf.never_played;
    let claim = ctx
        .prefs
        .format(move |l| i18n::stats_never_played(l, never));
    let scope = if stats.period == "all" {
        dom! { <span class="hidden" /> }
    } else {
        dom! { <span class={format!("ml-3 align-middle {META}")}>{ctx.prefs.text(Msg::StatsAllTimeNote)}</span> }
    };
    let rows = [
        (
            Msg::StatsTracksPlayed,
            shelf.tracks.heard,
            shelf.tracks.total,
        ),
        (
            Msg::StatsAlbumsPlayed,
            shelf.albums.heard,
            shelf.albums.total,
        ),
        (
            Msg::StatsArtistsPlayed,
            shelf.artists.heard,
            shelf.artists.total,
        ),
        (
            Msg::StatsTracksAnalysed,
            shelf.analysis.done,
            shelf.analysis.total,
        ),
    ];
    let cells: Vec<DomNode> = rows
        .into_iter()
        .map(|(label, part, whole)| {
            let pct = percent(part, whole);
            let bar = format!("transform: scaleX({});", (pct as f64 / 100.0).clamp(0.0, 1.0));
            dom! {
                <div class="flex flex-col gap-3" data-stats="coverage">
                    <dd class={format!("{FIGURE} text-3xl")}>{pct.to_string()}<span class="text-base font-normal text-[var(--text-muted)] tracking-normal">"%"</span></dd>
                    <div class="relative h-[2px] w-full bg-white/[0.07]">
                        <div class="absolute inset-y-0 left-0 w-full origin-left bg-brand transition-transform duration-700" style={bar}></div>
                    </div>
                    <div class="flex flex-col gap-0.5">
                        <dt class={LABEL}>{ctx.prefs.text(label)}</dt>
                        <p class={META}>{ctx.prefs.format(move |l| i18n::stats_part_of(l, part, whole))}</p>
                    </div>
                </div>
            }
        })
        .collect();
    let shuffle = if never > 0 {
        let busy: Value<Option<String>> = Value::new(None);
        let pending = busy.map(|b| b.is_some());
        let play = bind!(ctx, busy, |_| play_slice(
            &ctx,
            &busy,
            "never",
            "of=never&limit=40",
            0
        ));
        dom! {
            <button type="button" data-testid="stats-shuffle-unplayed" class={format!("{BUTTON} self-start")} disabled={flag(pending)} on_click={play}>
                {icon("shuffle", "w-4 h-4")}
                {ctx.prefs.text(Msg::StatsShuffleUnplayed)}
            </button>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! {
        <div class="flex flex-col gap-10">
            <div class="flex flex-wrap items-baseline justify-between gap-x-10 gap-y-2 border-b border-white/[0.08] pb-4">
                <h2 class="text-2xl md:text-3xl leading-[1.2] font-light tracking-[-0.02em] text-[var(--text-primary)]" data-stats="never-played">{claim}{scope}</h2>
            </div>
            <dl class="grid grid-cols-2 gap-x-6 gap-y-8 sm:grid-cols-4 sm:gap-x-8">{..cells}</dl>
            {shuffle}
            {decades(ctx, &shelf.decades)}
        </div>
    }
}

/// The disc sizes and labels of upstream `Decades`, in a 100-wide box: (centre x, radius) per decade.
pub fn decade_discs(decades: &[Decade]) -> Vec<(f64, f64)> {
    let max = decades.iter().map(|d| d.albums).max().unwrap_or(0) as f64;
    let w = 100.0;
    let gaps = (decades.len().max(2) - 1) as f64;
    let max_r = (w / (2.0 * (gaps + 1.0)) * 0.92).min(9.5);
    let min_r = (max_r * 0.32).min(2.6);
    let step = (w - max_r * 2.0) / gaps;
    decades
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let share = if max > 0.0 {
                d.albums as f64 / max
            } else {
                0.0
            };
            (
                max_r + i as f64 * step,
                (min_r * min_r + share * (max_r * max_r - min_r * min_r)).sqrt(),
            )
        })
        .collect()
}

/// The decade with most albums, and the least-played one among decades with three or more albums (none when it
/// is the same decade).
pub fn decade_claims(decades: &[Decade]) -> Option<(i32, Option<i32>)> {
    let biggest = decades.iter().fold(None::<&Decade>, |a, d| match a {
        Some(a) if d.albums <= a.albums => Some(a),
        _ => Some(d),
    })?;
    let coldest = decades
        .iter()
        .filter(|d| d.albums >= 3)
        .fold(None::<&Decade>, |a, d| match a {
            Some(a) if (d.heard as f64 / d.albums as f64) >= (a.heard as f64 / a.albums as f64) => {
                Some(a)
            }
            _ => Some(d),
        });
    Some((
        biggest.decade,
        coldest.map(|c| c.decade).filter(|c| *c != biggest.decade),
    ))
}

fn decades(ctx: &Ctx, decades: &[Decade]) -> DomNode {
    if decades.len() < 2 || decades.iter().all(|d| d.albums == 0) {
        return dom! { <span class="hidden" /> };
    }
    let discs = decade_discs(decades);
    let max_r = discs
        .iter()
        .map(|(_, r)| *r)
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let h = max_r * 2.0 + 4.0;
    let cy = h / 2.0;
    let locale = ctx.prefs.current();
    let el = |tag: &'static str, attrs: &[(&'static str, String)]| {
        attrs
            .iter()
            .fold(vertigo::DomElement::new(tag), |e, (k, v)| {
                e.attr(*k, v.clone())
            })
    };
    let f = |x: f64| format!("{x:.2}");
    let svg = el(
        "svg",
        &[
            ("viewBox", format!("0 0 100 {}", f(h))),
            ("class", "w-full".into()),
            ("aria-hidden", "true".into()),
        ],
    );
    svg.add_child(el(
        "line",
        &[
            ("x1", "0".into()),
            ("y1", f(cy)),
            ("x2", "100".into()),
            ("y2", f(cy)),
            ("stroke", "rgba(255,255,255,0.12)".into()),
            ("stroke-width", "0.3".into()),
        ],
    ));
    for (d, &(cx, r)) in decades.iter().zip(&discs) {
        let heard = if d.albums > 0 {
            d.heard as f64 / d.albums as f64
        } else {
            0.0
        };
        let fill_h = 2.0 * r * heard;
        let clip = format!("decade-fill-{}", d.decade);
        let g = el("g", &[("data-decade", d.decade.to_string())])
            .child(
                el("title", &[]).child(vertigo::DomText::new(i18n::stats_decade_title(
                    locale, d.decade, d.heard, d.albums,
                ))),
            )
            .child(el(
                "circle",
                &[
                    ("cx", f(cx)),
                    ("cy", f(cy)),
                    ("r", f(r)),
                    ("fill", "rgba(255,255,255,0.06)".into()),
                    ("stroke", "rgba(255,255,255,0.22)".into()),
                    ("stroke-width", "0.4".into()),
                ],
            ))
            .child(el("clipPath", &[("id", clip.clone())]).child(el(
                "rect",
                &[
                    ("x", f(cx - r)),
                    ("y", f(cy + r - fill_h)),
                    ("width", f(2.0 * r)),
                    ("height", f(fill_h)),
                ],
            )))
            .child(el(
                "circle",
                &[
                    ("cx", f(cx)),
                    ("cy", f(cy)),
                    ("r", f(r)),
                    ("fill", "var(--color-brand)".into()),
                    ("clip-path", format!("url(#{clip})")),
                    ("data-heard", d.heard.to_string()),
                ],
            ));
        svg.add_child(g);
    }
    let labels: Vec<DomNode> = decades
        .iter()
        .zip(&discs)
        .map(|(d, (cx, _))| {
            let style = format!("left: {cx:.2}%;");
            dom! { <span class={format!("absolute -translate-x-1/2 tabular-nums {META}")} style={style}>{format!("{:02}", d.decade.rem_euclid(100))}</span> }
        })
        .collect();
    let caption = match decade_claims(decades) {
        Some((most, coldest)) => ctx
            .prefs
            .format(move |l| i18n::stats_decades_line(l, most, coldest)),
        None => ctx.prefs.format(|_| String::new()),
    };
    let chart: DomNode = svg.into();
    dom! {
        <figure class="m-0 grid items-center gap-x-12 gap-y-6 sm:grid-cols-[minmax(0,1.35fr)_minmax(0,1fr)]" data-stats="decades">
            <div class="flex flex-col gap-2">
                {chart}
                <div class="relative h-4">{..labels}</div>
            </div>
            <figcaption class="flex flex-col gap-2 max-w-[34ch]">
                <p class="text-sm text-[var(--text-secondary)]">{caption}</p>
                <p class={META}>{ctx.prefs.text(Msg::StatsDecadesKey)}</p>
            </figcaption>
        </figure>
    }
}

/// "Other stats": play sources and podcasts & audiobooks (upstream `also` chapter; "library vs played" needs
/// analysis, M-STATS S2).
pub fn other(ctx: &Ctx, stats: &Rc<StatsResponse>) -> DomNode {
    let note = if stats.period == "all" {
        dom! { <span class="hidden" /> }
    } else {
        dom! { <p class={META}>{ctx.prefs.text(Msg::StatsAllTimeNote)}</p> }
    };
    let sources = if stats.listening.plays > 0 {
        column(
            ctx,
            Msg::StatsPlaySources,
            source_split(ctx, stats),
            "sources",
        )
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! {
        <div class="flex flex-col gap-5">
            {note}
            <div class="grid gap-x-12 gap-y-10 sm:grid-cols-2 lg:grid-cols-3">
                {column(ctx, Msg::StatsSpokenWord, spoken(ctx, stats), "spoken")}
                {sources}
            </div>
        </div>
    }
}

fn column(ctx: &Ctx, label: Msg, body: DomNode, key: &'static str) -> DomNode {
    dom! {
        <div class="flex flex-col gap-4" data-stats={key}>
            <h3 class={LABEL}>{ctx.prefs.text(label)}</h3>
            {body}
        </div>
    }
}

/// The two sources upstream counts, as (key, plays) with plays > 0.
pub fn source_segments(
    by_source: &std::collections::BTreeMap<String, i64>,
) -> Vec<(&'static str, i64)> {
    ["LIBRARY", "SUBSONIC"]
        .into_iter()
        .map(|k| (k, by_source.get(k).copied().unwrap_or(0)))
        .filter(|(_, n)| *n > 0)
        .collect()
}

fn source_name(locale: Locale, key: &str) -> String {
    match key {
        "SUBSONIC" => Msg::StatsSourceSubsonic.text(locale).to_owned(),
        _ => Msg::StatsSourceLibrary.text(locale).to_owned(),
    }
}

fn source_split(ctx: &Ctx, stats: &StatsResponse) -> DomNode {
    let plays = stats.listening.plays;
    let segments = source_segments(&stats.listening.by_source);
    let Some(&(dominant, n)) = segments.iter().max_by_key(|(_, n)| *n) else {
        return dom! { <span class="hidden" /> };
    };
    // A bar of one segment at 100 % says nothing: one source over 97 % gets one line instead.
    if n as f64 / plays as f64 >= 0.97 {
        return dom! {
            <p class="text-sm text-[var(--text-secondary)] max-w-[44ch]" data-stats="all-from">
                {ctx.prefs.format(move |l| i18n::stats_all_from(l, &source_name(l, dominant)))}
            </p>
        };
    }
    let bars: Vec<DomNode> = segments
        .iter()
        .map(|&(key, n)| {
            let ink = if key == "LIBRARY" { 100 } else { 62 };
            let style = format!(
                "width: {:.2}%; background: color-mix(in oklab, var(--color-brand) {ink}%, transparent);",
                n as f64 / plays as f64 * 100.0
            );
            dom! { <div style={style}></div> }
        })
        .collect();
    let rows: Vec<DomNode> = segments
        .iter()
        .map(|&(key, n)| {
            let pct = percent(n, plays);
            dom! {
                <div class="flex items-baseline justify-between gap-4 border-b border-white/[0.05] py-1.5 last:border-0">
                    <dt class="text-sm text-[var(--text-secondary)]">{ctx.prefs.format(move |l| source_name(l, key))}</dt>
                    <dd class={format!("{FIGURE} text-sm shrink-0")}>{pct.to_string()}<span class="text-xs font-normal text-[var(--text-muted)]">"%"</span></dd>
                </div>
            }
        })
        .collect();
    dom! {
        <div class="flex flex-col gap-4">
            <div class="flex h-2 w-full gap-[2px] overflow-hidden">{..bars}</div>
            <dl class="flex flex-col">{..rows}</dl>
        </div>
    }
}

fn spoken(ctx: &Ctx, stats: &StatsResponse) -> DomNode {
    let (books, pods) = (&stats.spoken.audiobooks, &stats.spoken.podcasts);
    if books.seconds == 0 && pods.seconds == 0 {
        return dom! { <p class="text-sm text-[var(--text-secondary)] max-w-[34ch]" data-stats="no-spoken">{ctx.prefs.text(Msg::StatsNoSpoken)}</p> };
    }
    let entry = |seconds: i64, podcasts: bool, lines: Rc<dyn Fn(Locale) -> Vec<String>>| {
        let value = ctx
            .prefs
            .format(move |l| i18n::stats_hours_value(l, seconds));
        let unit = ctx
            .prefs
            .format(move |l| i18n::stats_spoken_unit(l, podcasts).to_owned());
        let lines = ctx.prefs.format(move |l| lines(l).join("\n"));
        dom! {
            <div class="flex flex-col gap-1.5">
                <p class="flex items-baseline gap-2">
                    <span class={format!("{FIGURE} text-3xl")}>{value}</span>
                    <span class={LABEL}>{unit}</span>
                </p>
                <p class={format!("{META} max-w-[32ch] whitespace-pre-line")}>{lines}</p>
            </div>
        }
    };
    let books_entry = if books.seconds > 0 {
        let (f, ip, sa) = (books.finished, books.in_progress, books.set_aside);
        let current = books.current.as_ref().map(|c| (c.title.clone(), c.percent));
        let author = books.top_authors.first().map(|a| a.name.clone());
        entry(
            books.seconds,
            false,
            Rc::new(move |l| {
                i18n::stats_audiobook_lines(
                    l,
                    f,
                    ip,
                    sa,
                    current.as_ref().map(|(t, p)| (t.as_str(), *p)),
                    author.as_deref(),
                )
            }),
        )
    } else {
        dom! { <span class="hidden" /> }
    };
    let pods_entry = if pods.seconds > 0 {
        let (s, f, b) = (pods.subscriptions, pods.finished, pods.backlog);
        entry(
            pods.seconds,
            true,
            Rc::new(move |l| i18n::stats_podcast_lines(l, s, f, b)),
        )
    } else {
        dom! { <span class="hidden" /> }
    };
    dom! { <div class="flex flex-col gap-5">{books_entry}{pods_entry}</div> }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decade(decade: i32, albums: i64, heard: i64) -> Decade {
        serde_json::from_value(
            serde_json::json!({"decade": decade, "albums": albums, "heard": heard}),
        )
        .unwrap()
    }

    #[test]
    fn percent_rounds_and_guards_an_empty_whole() {
        assert_eq!(percent(19, 906), 2);
        assert_eq!(percent(1, 2), 50);
        assert_eq!(percent(3, 0), 0);
    }

    #[test]
    fn decade_claims_ignore_thin_decades_for_least_played() {
        let ds = [decade(1980, 2, 0), decade(1990, 7, 1), decade(2000, 9, 6)];
        assert_eq!(decade_claims(&ds), Some((2000, Some(1990))));
        // The biggest decade being the coldest says nothing more.
        let ds = [decade(1990, 2, 2), decade(2000, 9, 0)];
        assert_eq!(decade_claims(&ds), Some((2000, None)));
        assert_eq!(decade_claims(&[]), None);
    }

    #[test]
    fn decade_discs_stay_inside_the_box_and_scale_by_area() {
        let ds = [decade(1970, 1, 0), decade(1980, 4, 0), decade(1990, 16, 0)];
        let discs = decade_discs(&ds);
        for (cx, r) in &discs {
            assert!(cx - r >= -1e-9 && cx + r <= 100.0 + 1e-9);
        }
        assert!(discs[0].1 < discs[1].1 && discs[1].1 < discs[2].1);
        assert!((discs[2].1 - 9.5).abs() < 1e-9 || discs[2].1 < 9.5);
    }

    #[test]
    fn sources_keep_upstream_order_and_skip_empty_ones() {
        let by: std::collections::BTreeMap<String, i64> = [
            ("SUBSONIC".to_owned(), 3),
            ("LIBRARY".to_owned(), 7),
            ("DISCOVER".to_owned(), 5),
        ]
        .into_iter()
        .collect();
        assert_eq!(source_segments(&by), [("LIBRARY", 7), ("SUBSONIC", 3)]);
        let only: std::collections::BTreeMap<String, i64> =
            [("LIBRARY".to_owned(), 0)].into_iter().collect();
        assert!(source_segments(&only).is_empty());
    }
}
