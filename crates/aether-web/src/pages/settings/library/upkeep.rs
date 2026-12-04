//! Library upkeep for administrators (M10 S16): clearing rebuildable caches (D-383), the analysis worker
//! count (D-253, applied at the next start) and the files the scanner could not read (D-383).

use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

use crate::i18n::{self, Msg};
use crate::ui::{Ctx, flag};

const BUTTON: &str = super::super::BUTTON;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Workers {
    workers: u32,
    running: Option<u32>,
    from_environment: bool,
    max_workers: u32,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
struct Unreadable {
    path: String,
    reason: String,
}

#[derive(Debug, Deserialize)]
struct UnreadableList {
    files: Vec<Unreadable>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Cleared {
    cleared_keys: u64,
}

pub fn render(ctx: &Ctx) -> DomNode {
    dom! {
        <div class="space-y-8">
            {caches(ctx)}
            {workers(ctx)}
            {super::remote_ml::render(ctx)}
            {unreadable(ctx)}
        </div>
    }
}

fn caches(ctx: &Ctx) -> DomNode {
    let busy = Value::new(false);
    let clear = bind!(ctx, busy, |_| {
        if transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        get_driver().spawn(bind!(ctx, busy, async move {
            let r = ctx
                .client
                .post_empty::<Cleared>("/api/system-settings/clear-caches")
                .await;
            busy.set(false);
            let l = ctx.prefs.current();
            ctx.notify(match r {
                Ok(c) => i18n::caches_cleared(l, c.cleared_keys),
                Err(e) => e.message,
            });
        }));
    });
    dom! {
        <section class="space-y-2" data-settings="library-caches">
            <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::CachesTitle)}</h2>
            <p class="t-meta">{ctx.prefs.text(Msg::CachesHint)}</p>
            <button type="button" data-testid="clear-caches" class={BUTTON} disabled={flag(busy.to_computed())} on_click={clear}>{ctx.prefs.text(Msg::CachesClear)}</button>
        </section>
    }
}

fn workers(ctx: &Ctx) -> DomNode {
    let state: Value<Option<Rc<Workers>>> = Value::new(None);
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, state, async move {
            if let Ok(w) = ctx.client.get::<Workers>("/api/analysis/workers").await {
                state.set(Some(Rc::new(w)));
            }
        }));
    }
    let body = state.render_value(bind!(ctx, state, |w: Option<Rc<Workers>>| {
        let Some(w) = w else {
            return dom! { <span class="hidden" /> };
        };
        let pick = bind!(ctx, state, |v: String| {
            let Ok(n) = v.parse::<u32>() else { return };
            get_driver().spawn(bind!(ctx, state, async move {
                match ctx.client.put::<_, Workers>("/api/analysis/workers", &json!({ "workers": n })).await {
                    Ok(w) => state.set(Some(Rc::new(w))),
                    Err(e) => ctx.notify(e.message),
                }
            }));
        });
        let options: Vec<DomNode> = (1..=w.max_workers.max(1))
            .map(|n| {
                let selected = if n == w.workers { "selected" } else { "" };
                let opt = vertigo::DomElement::new("option").attr("value", n.to_string()).child(vertigo::DomText::new(n.to_string()));
                if selected.is_empty() { opt.into() } else { opt.attr("selected", "selected").into() }
            })
            .collect();
        let note = if w.from_environment {
            Some(Msg::WorkersFromEnv)
        } else if w.running.is_some_and(|r| r != w.workers) {
            Some(Msg::WorkersAfterRestart)
        } else {
            None
        };
        let note = match note {
            Some(m) => dom! { <p class="t-meta" data-testid="workers-note">{ctx.prefs.text(m)}</p> },
            None => dom! { <span class="hidden" /> },
        };
        let disabled = Computed::from({
            let env = w.from_environment;
            move |_| env
        });
        dom! {
            <div class="space-y-2">
                <label class="flex items-center gap-3">
                    <span class="text-sm">{ctx.prefs.text(Msg::WorkersLabel)}</span>
                    <select id="analysis-workers" data-testid="analysis-workers" on_change={pick} disabled={flag(disabled)}
                        class="min-h-10 rounded-lg bg-white/5 border border-white/10 px-3 text-sm text-white">
                        {..options}
                    </select>
                </label>
                {note}
            </div>
        }
    }));
    dom! {
        <section class="space-y-2" data-settings="library-workers">
            <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::WorkersTitle)}</h2>
            <p class="t-meta">{ctx.prefs.text(Msg::WorkersHint)}</p>
            {body}
        </section>
    }
}

fn unreadable(ctx: &Ctx) -> DomNode {
    let items: Value<Option<Rc<Vec<Unreadable>>>> = Value::new(None);
    let reload = Rc::new(bind!(ctx, items, || {
        get_driver().spawn(bind!(ctx, items, async move {
            if let Ok(list) = ctx
                .client
                .get::<UnreadableList>("/api/library/unreadable")
                .await
            {
                items.set(Some(Rc::new(list.files)));
            }
        }));
    }));
    if get_driver().is_browser() {
        reload();
    }
    let body = items.render_value(bind!(ctx, reload, |items: Option<Rc<Vec<Unreadable>>>| {
        let Some(items) = items else {
            return dom! { <span class="hidden" /> };
        };
        if items.is_empty() {
            return dom! { <p class="t-meta" data-testid="unreadable-none">{ctx.prefs.text(Msg::UnreadableNone)}</p> };
        }
        let n = items.len();
        let rows: Vec<DomNode> = items
            .iter()
            .map(|u| {
                let path = u.path.clone();
                let retry = bind!(ctx, reload, path, |_| {
                    get_driver().spawn(bind!(ctx, reload, path, async move {
                        if ctx.client.post::<_, Json>("/api/library/unreadable/retry", &json!({ "path": path })).await.is_ok() {
                            ctx.notify(ctx.prefs.now(Msg::UnreadableQueued));
                        }
                        get_driver().sleep(1500).await;
                        reload();
                    }));
                });
                dom! {
                    <li class="flex items-center gap-4 py-3" data-unreadable-path={u.path.clone()}>
                        <span class="min-w-0 flex-1">
                            <span class="block truncate text-sm text-[var(--text-primary)]">{u.path.clone()}</span>
                            <span class="block truncate text-xs text-warning">{u.reason.clone()}</span>
                        </span>
                        <button type="button" data-testid="unreadable-retry" on_click={retry}
                            class="shrink-0 min-h-10 px-3 rounded-lg text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06]">{ctx.prefs.text(Msg::UnreadableRetry)}</button>
                    </li>
                }
            })
            .collect();
        dom! {
            <div>
                <p class="text-sm text-warning tabular-nums" data-testid="unreadable-count">{ctx.prefs.format(move |l| i18n::unreadable_count(l, n))}</p>
                <ul class="divide-y divide-white/[0.05] max-h-80 overflow-y-auto">{..rows}</ul>
            </div>
        }
    }));
    dom! {
        <section class="space-y-2" data-settings="library-unreadable">
            <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::UnreadableTitle)}</h2>
            <p class="t-meta">{ctx.prefs.text(Msg::UnreadableHint)}</p>
            {body}
        </section>
    }
}
