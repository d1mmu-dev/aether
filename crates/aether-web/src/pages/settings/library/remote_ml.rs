//! Remote machine learning (M12, D-395), Immich-style: the administrator lists server URLs, one per
//! line; audio analysis runs on the first that answers, else on this server. Each URL shows how it
//! answered its last check, with the error while it cannot be used.

use std::rc::Rc;

use serde::Deserialize;
use serde_json::{Value as Json, json};
use vertigo::{DomNode, Value, bind, dom, get_driver, transaction};

use crate::i18n::{self, Msg};
use crate::ui::{Ctx, INPUT, flag};

const BUTTON: &str = super::super::BUTTON;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    pub url: String,
    /// `ok`, `error` or `unknown`.
    pub health: String,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub tracks: u64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default)]
    machine_learning_urls: Vec<String>,
    #[serde(default)]
    machine_learning_servers: Vec<Server>,
}

/// The URLs typed in the box, one per line.
pub fn lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_owned)
        .collect()
}

fn row(ctx: &Ctx, s: &Server) -> DomNode {
    let l = ctx.prefs.current();
    let (dot, text) = match s.health.as_str() {
        "ok" => (
            "bg-success",
            i18n::remote_ml_ok(l, s.provider.as_deref().unwrap_or("?"), s.tracks),
        ),
        "error" => (
            "bg-danger-light",
            i18n::remote_ml_error(l, s.error.as_deref().unwrap_or("")),
        ),
        _ => (
            "bg-white/30",
            Msg::text(Msg::RemoteMlUnchecked, l).to_owned(),
        ),
    };
    let text_class = if s.health == "error" {
        "block text-xs text-danger-light break-words"
    } else {
        "block text-xs text-[var(--text-muted)]"
    };
    dom! {
        <li class="flex items-start gap-3 py-2" data-remote-ml={s.url.clone()} data-health={s.health.clone()}>
            <span aria-hidden="true" class={format!("mt-1.5 h-2 w-2 shrink-0 rounded-full {dot}")}></span>
            <span class="min-w-0 flex-1">
                <span class="block truncate text-sm text-[var(--text-primary)]">{s.url.clone()}</span>
                <span class={text_class}>{text}</span>
            </span>
        </li>
    }
}

pub fn render(ctx: &Ctx) -> DomNode {
    let text = Value::new(String::new());
    let servers: Value<Option<Rc<Vec<Server>>>> = Value::new(None);
    let busy = Value::new(false);
    let load = Rc::new(bind!(ctx, text, servers, |fill: bool| {
        get_driver().spawn(bind!(ctx, text, servers, async move {
            if let Ok(s) = ctx.client.get::<Settings>("/api/system-settings").await {
                if fill {
                    text.set(s.machine_learning_urls.join("\n"));
                }
                servers.set(Some(Rc::new(s.machine_learning_servers)));
            }
        }));
    }));
    if get_driver().is_browser() {
        load(true);
    }
    let save = bind!(ctx, text, busy, load, |_| {
        if transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        let urls = lines(&transaction(|c| text.get(c)));
        get_driver().spawn(bind!(ctx, busy, load, async move {
            let r = ctx
                .client
                .post::<_, Json>(
                    "/api/system-settings",
                    &json!({ "machineLearningUrls": urls }),
                )
                .await;
            busy.set(false);
            match r {
                Ok(_) => {
                    ctx.notify(ctx.prefs.now(Msg::RemoteMlSaved));
                    load(true);
                }
                Err(e) => ctx.notify(e.message),
            }
        }));
    });
    let set = bind!(text, |v: String| text.set(v));
    let list = servers.render_value(bind!(ctx, |s: Option<Rc<Vec<Server>>>| {
        let Some(s) = s.filter(|s| !s.is_empty()) else {
            return dom! { <p class="t-meta" data-testid="remote-ml-none">{ctx.prefs.text(Msg::RemoteMlNone)}</p> };
        };
        let rows: Vec<DomNode> = s.iter().map(|s| row(&ctx, s)).collect();
        dom! { <ul class="divide-y divide-white/[0.05]" data-testid="remote-ml-servers">{..rows}</ul> }
    }));
    dom! {
        <section class="space-y-3" data-settings="library-remote-ml">
            <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::RemoteMlTitle)}</h2>
            <p class="t-meta">{ctx.prefs.text(Msg::RemoteMlHint)}</p>
            <label class="block space-y-1">
                <span class="text-sm">{ctx.prefs.text(Msg::RemoteMlUrls)}</span>
                <textarea id="remote-ml-urls" name="remote-ml-urls" rows="3" spellcheck="false"
                    placeholder="http://gpu-host:3033" class={format!("{INPUT} font-mono text-sm resize-y")}
                    value={text.to_computed()} on_input={set}></textarea>
            </label>
            <button type="button" data-testid="remote-ml-save" class={BUTTON} disabled={flag(busy.to_computed())} on_click={save}>
                {ctx.prefs.text(Msg::RemoteMlSave)}
            </button>
            {list}
        </section>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_url_per_line_without_blanks() {
        assert_eq!(
            lines(" http://a:3033 \n\n\thttp://b\n"),
            ["http://a:3033", "http://b"]
        );
        assert!(lines("  \n").is_empty());
    }
}
