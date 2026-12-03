//! Play-history cleanup (upstream `FalseStarts`): plays recorded before 1.10.1 include tracks skipped while
//! loading; the only evidence is the gap to the next play, so only provable false starts are raised. Runs on
//! demand: Scan reads `/stats/false-starts`; Merge collapses duplicate rows; Remove (asks once more with the
//! real number) deletes the skipped plays of the picked tracks; Ignore stops raising them; Restore undoes an
//! ignore. Every action re-reads the audit.

use std::collections::BTreeSet;
use std::rc::Rc;

use aether_api_types::stats::{FalseStartAudit, TrackIdsBody};
use serde_json::Value as Json;
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

use crate::i18n::{self, Locale, Msg};
use crate::icons::icon;
use crate::ui::{Ctx, flag};

/// Upstream `MAX_TRACKS_PER_ACTION`: the server refuses larger requests.
pub const MAX_PER_ACTION: usize = 2000;
/// Rows per page (upstream fits rows to the panel height; chapters here scroll).
pub const PAGE: usize = 8;

struct AuditSnap(FalseStartAudit);

#[derive(Clone)]
struct Audit(Rc<AuditSnap>);

impl PartialEq for Audit {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// What the last action said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Note {
    Merged(i64),
    Removed(i64, i64),
    Ignored(i64),
    Restored,
}

impl Note {
    fn text(self, l: Locale) -> String {
        match self {
            Note::Merged(n) => i18n::false_merged(l, n),
            Note::Removed(r, t) => i18n::false_removed(l, r, t),
            Note::Ignored(n) => i18n::false_ignored(l, n),
            Note::Restored => Msg::FalseRestored.text(l).to_owned(),
        }
    }
}

#[derive(Clone)]
struct State {
    ctx: Ctx,
    audit: Value<Option<Audit>>,
    picked: Value<BTreeSet<String>>,
    busy: Value<bool>,
    arming: Value<bool>,
    note: Value<Option<Note>>,
    error: Value<Option<Msg>>,
    show_ignored: Value<bool>,
    page: Value<usize>,
    elapsed: Value<u32>,
}

/// Pages for `n` rows (at least one) and the clamped current page.
pub fn paging(n: usize, page: usize) -> (usize, usize) {
    let pages = n.div_ceil(PAGE).max(1);
    (pages, page.min(pages - 1))
}

impl State {
    fn load(&self) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.busy.set(true);
        self.error.set(None);
        self.elapsed.set(0);
        let me = self.clone();
        // No invented progress: it says it is scanning and, after a while, for how long.
        get_driver().spawn(bind!(me, async move {
            loop {
                get_driver().sleep(1000).await;
                if !transaction(|c| me.busy.get(c)) {
                    break;
                }
                let n = transaction(|c| me.elapsed.get(c));
                me.elapsed.set(n + 1);
            }
        }));
        get_driver().spawn(async move {
            match me
                .ctx
                .client
                .get::<FalseStartAudit>("/api/stats/false-starts")
                .await
            {
                Ok(a) => {
                    me.audit.set(Some(Audit(Rc::new(AuditSnap(a)))));
                    me.picked.set(BTreeSet::new());
                    me.page.set(0);
                    me.arming.set(false);
                }
                Err(_) => me.error.set(Some(Msg::FalseLoadFailed)),
            }
            me.busy.set(false);
        });
    }

    fn act(&self, action: &'static str, ids: Vec<String>) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.busy.set(true);
        self.error.set(None);
        let me = self.clone();
        get_driver().spawn(async move {
            let path = format!("/api/stats/false-starts/{action}");
            match me
                .ctx
                .client
                .post::<_, Json>(&path, &TrackIdsBody { track_ids: ids })
                .await
            {
                Ok(r) => {
                    let n = |k: &str| r.get(k).and_then(Json::as_i64).unwrap_or(0);
                    me.note.set(Some(match action {
                        "collapse" => Note::Merged(n("removed")),
                        "remove" => Note::Removed(n("removed"), n("tracks")),
                        "ignore" => Note::Ignored(n("ignored")),
                        _ => Note::Restored,
                    }));
                    me.busy.set(false);
                    me.load();
                }
                Err(_) => {
                    me.error.set(Some(Msg::FalseActionFailed));
                    me.busy.set(false);
                }
            }
        });
    }
}

const SMALL: &str = "text-sm text-[var(--text-secondary)] hover:text-white transition-colors rounded focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-white/60";
const BUTTON: &str = "inline-flex items-center gap-2 rounded-full bg-white/[0.06] px-4 min-h-10 text-sm text-[var(--text-primary)] hover:bg-white/10 disabled:opacity-60";
const META: &str = "text-xs text-[var(--text-muted)]";

pub fn false_starts(ctx: &Ctx) -> DomNode {
    let s = State {
        ctx: ctx.clone(),
        audit: Value::new(None),
        picked: Value::new(BTreeSet::new()),
        busy: Value::new(false),
        arming: Value::new(false),
        note: Value::new(None),
        error: Value::new(None),
        show_ignored: Value::new(false),
        page: Value::new(0),
        elapsed: Value::new(0),
    };
    let error = Computed::from(bind!(ctx, s, |c| {
        s.error
            .get(c)
            .map(|m| m.text(ctx.prefs.locale.get(c)).to_owned())
            .unwrap_or_default()
    }));
    let body = s
        .audit
        .render_value(bind!(ctx, s, |audit: Option<Audit>| match audit {
            None => intro(&ctx, &s),
            Some(a) => results(&ctx, &s, a),
        }));
    dom! {
        <div class="flex flex-col gap-6" data-stats="false-starts">
            {body}
            <p class="text-xs text-danger-light" role="alert" data-stats="false-error">{error}</p>
        </div>
    }
}

fn intro(ctx: &Ctx, s: &State) -> DomNode {
    let scan = bind!(s, |_| s.load());
    let scanning = Computed::from(bind!(ctx, s, |c| {
        if !s.busy.get(c) {
            return String::new();
        }
        let word = Msg::FalseScanning.text(ctx.prefs.locale.get(c));
        let n = s.elapsed.get(c);
        if n >= 3 {
            format!("{word} · {n}s")
        } else {
            word.to_owned()
        }
    }));
    dom! {
        <div class="flex flex-col gap-4 items-start">
            <p class="text-sm text-[var(--text-secondary)] max-w-[76ch]">{ctx.prefs.text(Msg::FalseIntro)}</p>
            <button type="button" data-testid="false-scan" class={BUTTON} disabled={flag(s.busy.to_computed())} on_click={scan}>{ctx.prefs.text(Msg::FalseScan)}</button>
            <p class={META} aria-live="polite" data-stats="false-scanning">{scanning}</p>
        </div>
    }
}

fn figure(ctx: &Ctx, n: usize, label: Msg, brand: bool, key: &'static str) -> DomNode {
    let colour = if brand {
        "text-brand"
    } else {
        "text-[var(--text-primary)]"
    };
    dom! {
        <div class="flex flex-col gap-1.5" data-false={key}>
            <span class={format!("font-semibold tabular-nums tracking-tight text-3xl {colour}")}>{ctx.prefs.format(move |l| i18n::grouped(l, n as i64))}</span>
            <span class="text-xs font-semibold uppercase tracking-wide text-[var(--text-secondary)] leading-snug">{ctx.prefs.text(label)}</span>
        </div>
    }
}

fn results(ctx: &Ctx, s: &State, audit: Audit) -> DomNode {
    let a = &audit.0.0;
    let too_short = if a.too_short > 0 {
        figure(ctx, a.too_short, Msg::FalseTooShort, false, "too-short")
    } else {
        dom! { <span class="hidden" /> }
    };
    let merge = if a.collapsible_rows > 0 {
        let (rows, listens, dups, n) = (
            a.total_rows,
            a.total_listens,
            a.duplicate_rows,
            a.collapsible_rows,
        );
        let go = bind!(s, |_| s.act("collapse", Vec::new()));
        dom! {
            <div class="flex flex-col gap-3 items-start" data-stats="false-merge">
                <p class="text-sm text-[var(--text-secondary)] max-w-[58ch]">{ctx.prefs.format(move |l| i18n::false_records_line(l, rows, listens, dups))}</p>
                <button type="button" data-testid="false-merge" class={BUTTON} disabled={flag(s.busy.to_computed())} on_click={go}>{ctx.prefs.format(move |l| i18n::false_merge(l, n))}</button>
            </div>
        }
    } else {
        dom! { <span class="hidden" /> }
    };
    let note = Computed::from(bind!(ctx, s, |c| s
        .note
        .get(c)
        .map(|n| n.text(ctx.prefs.locale.get(c)))
        .unwrap_or_default()));
    let list = Computed::from(bind!(s, |c| (
        s.show_ignored.get(c),
        s.page.get(c),
        s.picked.get(c)
    )))
    .render_value(bind!(ctx, s, audit, |(ignored, page, picked)| listing(
        &ctx, &s, &audit, ignored, page, &picked
    )));
    let actions = Computed::from(bind!(s, |c| (
        s.picked.get(c),
        s.show_ignored.get(c),
        s.arming.get(c)
    )))
    .render_value(bind!(ctx, s, audit, |(picked, ignored, arming)| {
        picked_actions(&ctx, &s, &audit, &picked, ignored, arming)
    }));
    dom! {
        <div class="flex flex-col gap-6">
            <div class="flex flex-wrap items-end gap-x-12 gap-y-4">
                {figure(ctx, a.skipped, Msg::FalseSkipped, true, "skipped")}
                {figure(ctx, a.heard, Msg::FalseConfirmed, false, "heard")}
                {figure(ctx, a.unclear, Msg::FalseUnclear, false, "unclear")}
                {too_short}
                {figure(ctx, a.total_listens, Msg::FalseTotal, false, "total")}
            </div>
            {merge}
            <p class="text-sm text-[var(--text-primary)]" data-stats="false-note">{note}</p>
            {list}
            {actions}
        </div>
    }
}

fn listing(
    ctx: &Ctx,
    s: &State,
    audit: &Audit,
    ignored: bool,
    page: usize,
    picked: &BTreeSet<String>,
) -> DomNode {
    let a = &audit.0.0;
    let toggle_ignored = bind!(s, |_| {
        let now = transaction(|c| s.show_ignored.get(c));
        s.show_ignored.set(!now);
        s.page.set(0);
    });
    if a.tracks.is_empty() && !ignored {
        let show = if a.ignored.is_empty() {
            dom! { <span class="hidden" /> }
        } else {
            let n = a.ignored.len();
            dom! { <button type="button" data-testid="false-show-ignored" class={SMALL} on_click={toggle_ignored}>{ctx.prefs.format(move |l| i18n::false_show_ignored(l, n))}</button> }
        };
        return dom! {
            <p class="text-sm text-[var(--text-secondary)] max-w-[52ch] flex flex-wrap gap-x-2" data-stats="false-nothing">
                {ctx.prefs.text(Msg::FalseNothing)}
                {show}
            </p>
        };
    }
    let count = if ignored {
        a.ignored.len()
    } else {
        a.tracks.len()
    };
    if count == 0 {
        return dom! { <span class="hidden" /> };
    }
    let (pages, at) = paging(count, page);
    let from = at * PAGE;
    let to = (from + PAGE).min(count);
    let head = if ignored {
        let n = a.ignored.len();
        dom! { <span class={META}>{ctx.prefs.format(move |l| i18n::false_ignored_count(l, n))}</span> }
    } else {
        let all: Vec<String> = a.tracks.iter().map(|t| t.track_id.clone()).collect();
        let selectable = all.len().min(MAX_PER_ACTION);
        let all_picked = selectable > 0 && picked.len() == selectable;
        let pick_all = bind!(s, all, |_| {
            if all_picked {
                s.picked.set(BTreeSet::new());
            } else {
                s.picked
                    .set(all.iter().take(MAX_PER_ACTION).cloned().collect());
            }
        });
        let plays: usize = a
            .tracks
            .iter()
            .filter(|t| picked.contains(&t.track_id))
            .map(|t| t.skipped)
            .sum();
        let (n_picked, n_all) = (picked.len(), all.len());
        let label = ctx.prefs.format(move |l| {
            if all_picked {
                Msg::FalseSelectNone.text(l).to_owned()
            } else {
                i18n::false_select_all(l, selectable)
            }
        });
        let line = ctx.prefs.format(move |l| {
            if n_picked > 0 {
                i18n::false_selection(l, n_picked, plays)
            } else {
                i18n::false_tracks_found(l, n_all)
            }
        });
        dom! {
            <div class="contents">
                <button type="button" data-testid="false-select-all" class={SMALL} on_click={pick_all}>{label}</button>
                <span class={format!("{META} truncate")} data-stats="false-selection">{line}</span>
            </div>
        }
    };
    let rows: Vec<DomNode> = if ignored {
        a.ignored[from..to]
            .iter()
            .map(|t| {
                let (title, artist, id) = (t.title.clone(), t.artist.clone(), t.track_id.clone());
                let restore = bind!(s, id, |_| s.act("restore", vec![id.clone()]));
                dom! {
                    <li class="flex items-center gap-4 py-3" data-false-ignored={t.track_id.clone()}>
                        <span class="min-w-0 flex-1">
                            <span class="block truncate text-sm text-[var(--text-primary)]">{title}</span>
                            <span class={format!("block truncate {META}")}>{artist}</span>
                        </span>
                        <button type="button" data-testid="false-restore" class="shrink-0 h-9 px-3 rounded-lg text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06] disabled:opacity-60" disabled={flag(s.busy.to_computed())} on_click={restore}>{ctx.prefs.text(Msg::FalseRestore)}</button>
                    </li>
                }
            })
            .collect()
    } else {
        a.tracks[from..to]
            .iter()
            .map(|t| {
                let on = picked.contains(&t.track_id);
                let id = t.track_id.clone();
                let flip = bind!(s, id, |_| {
                    let mut now = transaction(|c| s.picked.get(c));
                    if !now.remove(&id) {
                        now.insert(id.clone());
                    }
                    s.picked.set(now);
                });
                let (title, artist) = (t.title.clone(), t.artist.clone());
                let (skipped, listens, heard) = (t.skipped, t.listens, t.heard);
                let (duration, required, shortest) = (t.duration_seconds, t.required_seconds, t.shortest_run_seconds);
                let counts = ctx.prefs.format(move |l| i18n::false_counts(l, skipped, listens, heard).0);
                let rest = ctx.prefs.format(move |l| i18n::false_counts(l, skipped, listens, heard).1);
                let rule = ctx.prefs.format(move |l| i18n::false_rule(l, duration, required, shortest));
                let checked = if on { "true" } else { "false" };
                dom! {
                    <li data-false-track={t.track_id.clone()}>
                        <label class="flex items-center gap-4 py-3 cursor-pointer">
                            <input type="checkbox" data-checked={checked} checked={flag(Computed::from(move |_| on))} on_change={flip} class="w-4 h-4 shrink-0 accent-[var(--color-brand)]" />
                            <span class="min-w-0 flex-1">
                                <span class="block truncate text-sm text-[var(--text-primary)]">{title}</span>
                                <span class={format!("block truncate {META}")}>{artist}</span>
                            </span>
                            <span class="min-w-0 max-w-[55%] text-right">
                                <span class={format!("block truncate {META}")}><span class="text-brand">{counts}</span>{rest}</span>
                                <span class={format!("block truncate {META}")}>{rule}</span>
                            </span>
                        </label>
                    </li>
                }
            })
            .collect()
    };
    let foot_toggle = if a.ignored.is_empty() {
        dom! { <span></span> }
    } else {
        let n = a.ignored.len();
        let label = ctx.prefs.format(move |l| {
            if ignored {
                Msg::FalseBackToResults.text(l).to_owned()
            } else {
                i18n::false_show_ignored(l, n)
            }
        });
        dom! { <button type="button" data-testid="false-show-ignored" class={format!("h-9 {SMALL}")} on_click={toggle_ignored}>{label}</button> }
    };
    let pager = if pages > 1 {
        let prev = bind!(s, |_| s.page.set(at.saturating_sub(1)));
        let next = bind!(s, |_| s.page.set(at + 1));
        let (f, t2) = (from + 1, to);
        dom! {
            <div class="flex items-center gap-1">
                <span class={format!("{META} mr-2")} data-stats="false-page">{ctx.prefs.format(move |l| i18n::false_page(l, f, t2, count))}</span>
                <button type="button" data-testid="false-prev" aria-label={ctx.prefs.text(Msg::FalsePrevPage)} disabled={flag(Computed::from(move |_| at == 0))} on_click={prev}
                    class="w-9 h-9 flex items-center justify-center rounded-lg text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06] disabled:opacity-30">{icon("chevron-left", "w-4 h-4")}</button>
                <button type="button" data-testid="false-next" aria-label={ctx.prefs.text(Msg::FalseNextPage)} disabled={flag(Computed::from(move |_| at + 1 >= pages))} on_click={next}
                    class="w-9 h-9 flex items-center justify-center rounded-lg text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06] disabled:opacity-30">{icon("chevron-right", "w-4 h-4")}</button>
            </div>
        }
    } else {
        dom! { <span></span> }
    };
    dom! {
        <div class="flex flex-col">
            <div class="flex items-center justify-between gap-4 pb-3 border-b border-white/[0.08]">{head}</div>
            <ul class="divide-y divide-white/[0.05]">{..rows}</ul>
            <div class="flex items-center justify-between gap-4 border-t border-white/[0.08] pt-2">{foot_toggle}{pager}</div>
        </div>
    }
}

fn picked_actions(
    ctx: &Ctx,
    s: &State,
    audit: &Audit,
    picked: &BTreeSet<String>,
    ignored: bool,
    arming: bool,
) -> DomNode {
    if picked.is_empty() || ignored {
        return dom! { <span class="hidden" /> };
    }
    let a = &audit.0.0;
    let plays: usize = a
        .tracks
        .iter()
        .filter(|t| picked.contains(&t.track_id))
        .map(|t| t.skipped)
        .sum();
    let n = picked.len();
    let ids: Vec<String> = picked.iter().cloned().collect();
    let remove = bind!(s, ids, |_| {
        if transaction(|c| s.arming.get(c)) {
            s.act("remove", ids.clone());
        } else {
            s.arming.set(true);
        }
    });
    let disarm = bind!(s, || s.arming.set(false));
    let ignore = bind!(s, ids, |_| s.act("ignore", ids.clone()));
    let armed = arming.then_some(plays);
    let label = ctx
        .prefs
        .format(move |l| i18n::false_remove_button(l, n, armed));
    let tone = if arming {
        "bg-brand text-black hover:bg-brand-hover"
    } else {
        "bg-white/[0.06] text-[var(--text-primary)] hover:bg-white/10"
    };
    dom! {
        <div class="flex flex-col gap-3" data-stats="false-actions">
            <p class="text-sm text-[var(--text-secondary)] max-w-[62ch]">
                <span class="text-[var(--text-primary)]">{ctx.prefs.text(Msg::FalseWarnRemove)}</span>
                {ctx.prefs.text(Msg::FalseWarnRest)}
            </p>
            <div class="flex flex-wrap items-center gap-3">
                <button type="button" data-testid="false-remove" data-armed={arming.to_string()} on_click={remove} on_blur={disarm} disabled={flag(s.busy.to_computed())}
                    class={format!("inline-flex items-center gap-2 rounded-full px-4 min-h-10 text-sm disabled:opacity-60 {tone}")}>{label}</button>
                <button type="button" data-testid="false-ignore" on_click={ignore} disabled={flag(s.busy.to_computed())}
                    class="inline-flex items-center rounded-full px-4 min-h-10 text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06] disabled:opacity-60">{ctx.prefs.text(Msg::FalseIgnore)}</button>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paging_clamps_and_always_has_one_page() {
        assert_eq!(paging(0, 3), (1, 0));
        assert_eq!(paging(8, 0), (1, 0));
        assert_eq!(paging(9, 5), (2, 1));
        assert_eq!(paging(17, 1), (3, 1));
    }
}
