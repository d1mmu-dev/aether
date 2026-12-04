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
    #[serde(default)]
    has_machine_learning_api_key: bool,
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
    let key = Value::new(String::new());
    let has_key = Value::new(false);
    let load = Rc::new(bind!(ctx, text, servers, has_key, |fill: bool| {
        get_driver().spawn(bind!(ctx, text, servers, has_key, async move {
            if let Ok(s) = ctx.client.get::<Settings>("/api/system-settings").await {
                if fill {
                    text.set(s.machine_learning_urls.join("\n"));
                }
                has_key.set(s.has_machine_learning_api_key);
                servers.set(Some(Rc::new(s.machine_learning_servers)));
            }
        }));
    }));
    if get_driver().is_browser() {
        load(true);
    }
    let send = Rc::new(bind!(ctx, busy, load, key, |body: Json| {
        if transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        get_driver().spawn(bind!(ctx, busy, load, key, async move {
            let r = ctx
                .client
                .post::<_, Json>("/api/system-settings", &body)
                .await;
            busy.set(false);
            match r {
                Ok(_) => {
                    key.set(String::new());
                    ctx.notify(ctx.prefs.now(Msg::RemoteMlSaved));
                    load(true);
                }
                Err(e) => ctx.notify(e.message),
            }
        }));
    }));
    // A blank key field keeps the stored key; "Remove key" clears it.
    let save = bind!(text, key, send, |_| {
        let mut body = json!({ "machineLearningUrls": lines(&transaction(|c| text.get(c))) });
        let typed = transaction(|c| key.get(c)).trim().to_owned();
        if !typed.is_empty() {
            body["machineLearningApiKey"] = Json::String(typed);
        }
        send(body);
    });
    let clear_key = bind!(send, |_| send(json!({ "machineLearningApiKey": null })));
    let set = bind!(text, |v: String| text.set(v));
    let set_key = bind!(key, |v: String| key.set(v));
    let key_state = has_key.render_value(bind!(ctx, clear_key, |has: bool| {
        if has {
            dom! {
                <span class="flex flex-wrap items-center gap-3 text-xs text-[var(--text-muted)]">
                    <span data-testid="remote-ml-key-set">{ctx.prefs.text(Msg::RemoteMlKeySet)}</span>
                    <button type="button" data-testid="remote-ml-key-clear" class="text-brand hover:underline" on_click={clear_key.clone()}>
                        {ctx.prefs.text(Msg::RemoteMlKeyClear)}
                    </button>
                </span>
            }
        } else {
            dom! { <span class="text-xs text-[var(--text-muted)]" data-testid="remote-ml-key-none">{ctx.prefs.text(Msg::RemoteMlKeyNone)}</span> }
        }
    }));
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
            <label class="block space-y-1">
                <span class="text-sm">{ctx.prefs.text(Msg::RemoteMlKey)}</span>
                <input id="remote-ml-key" name="remote-ml-key" type="password" autocomplete="new-password" spellcheck="false"
                    class={format!("{INPUT} font-mono text-sm")} value={key.to_computed()} on_input={set_key} />
            </label>
            {key_state}
            <div>
                <button type="button" data-testid="remote-ml-save" class={BUTTON} disabled={flag(busy.to_computed())} on_click={save}>
                    {ctx.prefs.text(Msg::RemoteMlSave)}
                </button>
            </div>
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
