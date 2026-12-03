//! Songs deleted from the library while their files stay on disk (D-382): the scanner passes over them;
//! "Bring back" lifts that and queues the file to be read again.

use std::rc::Rc;

use serde::Deserialize;
use serde_json::json;
use vertigo::{DomNode, Value, bind, dom, get_driver};

use crate::i18n::Msg;
use crate::ui::{Ctx, flag};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hidden {
    path: String,
    title: String,
    artist_name: String,
    album_title: String,
}

#[derive(Debug, Deserialize)]
struct List {
    exclusions: Vec<Hidden>,
}

pub fn render(ctx: &Ctx) -> DomNode {
    let items: Value<Option<Rc<Vec<Hidden>>>> = Value::new(None);
    let busy = Value::new(false);
    let reload = Rc::new(bind!(ctx, items, || {
        get_driver().spawn(bind!(ctx, items, async move {
            if let Ok(list) = ctx.client.get::<List>("/api/library/exclusions").await {
                items.set(Some(Rc::new(list.exclusions)));
            }
        }));
    }));
    if get_driver().is_browser() {
        reload();
    }
    let body = items.render_value(bind!(ctx, busy, reload, |items: Option<Rc<Vec<Hidden>>>| {
        let Some(items) = items else {
            return dom! { <span class="hidden" /> };
        };
        if items.is_empty() {
            return dom! { <p class="t-meta" data-testid="hidden-none">{ctx.prefs.text(Msg::HiddenNone)}</p> };
        }
        let rows: Vec<DomNode> = items
            .iter()
            .map(|h| {
                let path = h.path.clone();
                let back = bind!(ctx, busy, reload, path, |_| {
                    busy.set(true);
                    get_driver().spawn(bind!(ctx, busy, reload, path, async move {
                        let r = ctx.client.post::<_, serde_json::Value>("/api/library/exclusions/restore", &json!({ "path": path })).await;
                        busy.set(false);
                        if r.is_ok() {
                            ctx.notify(ctx.prefs.now(Msg::HiddenBrought));
                        }
                        reload();
                    }));
                });
                let meta = format!("{} \u{00b7} {}", h.artist_name, h.album_title);
                dom! {
                    <li class="flex items-center gap-4 py-3" data-hidden-path={h.path.clone()}>
                        <span class="min-w-0 flex-1">
                            <span class="block truncate text-sm text-[var(--text-primary)]">{h.title.clone()}</span>
                            <span class="block truncate text-xs text-[var(--text-muted)]">{meta}</span>
                            <span class="block truncate text-xs text-[var(--text-muted)]">{h.path.clone()}</span>
                        </span>
                        <button type="button" data-testid="hidden-bring-back" disabled={flag(busy.to_computed())} on_click={back}
                            class="shrink-0 min-h-10 px-3 rounded-lg text-sm text-[var(--text-secondary)] hover:text-white hover:bg-white/[0.06] disabled:opacity-60">{ctx.prefs.text(Msg::HiddenBringBack)}</button>
                    </li>
                }
            })
            .collect();
        dom! { <ul class="divide-y divide-white/[0.05]">{..rows}</ul> }
    }));
    dom! {
        <section class="space-y-2" data-settings="library-hidden">
            <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::HiddenTitle)}</h2>
            <p class="t-meta">{ctx.prefs.text(Msg::HiddenHint)}</p>
            {body}
        </section>
    }
}
