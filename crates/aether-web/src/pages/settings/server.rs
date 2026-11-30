//! Supported server settings; runtime addresses and storage are read-only.
use crate::i18n::Msg;
use serde_json::{Value, json};

// Payloads may contain a credential. Never derive Debug or log them.
fn fanart_patch(enabled: bool, key: &str, clear: bool) -> Result<Value, Msg> {
    let mut body = json!({"fanartEnabled":enabled});
    if clear {
        body["fanartApiKey"] = Value::Null;
    } else if !key.trim().is_empty() {
        let key = key.trim();
        if key.chars().count() > 200 {
            return Err(Msg::ServerKeyTooLong);
        }
        body["fanartApiKey"] = json!(key);
    }
    Ok(body)
}
use crate::{
    api::client::load,
    i18n::UiError,
    ui::{Ctx, flag, resource_view},
};
use aether_api_types::auth::MeResponse;
use serde::Deserialize;
use std::rc::Rc;
use vertigo::{Computed, DomNode, Resource, Value as Signal, bind, dom, get_driver};
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    library_root: Option<String>,
    fanart_enabled: bool,
    has_fanart_api_key: bool,
    update_checks_enabled: bool,
}
#[derive(Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Public {
    public_url: String,
}
#[derive(Deserialize)]
struct Probe {
    success: bool,
}

pub fn render(ctx: &Ctx, me: Computed<Resource<Rc<MeResponse>>>) -> DomNode {
    resource_view(
        &ctx.prefs,
        me,
        bind!(ctx, |me: Rc<MeResponse>| {
            if !crate::auth::is_admin(&me) {
                return dom! {<span class="hidden"/>};
            }
            let revision = Signal::new(0_u32);
            let busy = Signal::new(false);
            let error = Signal::new(None::<UiError>);
            let notice = Signal::new(None::<Msg>);
            let refresh = bind!(revision, busy, error, |_| {
                if !vertigo::transaction(|c| busy.get(c)) {
                    error.set(None);
                    revision.change(|n| *n += 1);
                }
            });
            let content = revision.render_value(bind!(ctx, revision, busy, error, notice, |_| {
                let settings = load(bind!(ctx, async move {
                    ctx.client.get::<Settings>("/api/system-settings").await
                }));
                resource_view(
                    &ctx.prefs,
                    settings,
                    bind!(ctx, revision, busy, error, notice, |settings: Rc<
                        Settings,
                    >| {
                        body(
                            &ctx,
                            &settings,
                            revision.clone(),
                            busy.clone(),
                            error.clone(),
                            notice.clone(),
                        )
                    }),
                )
            }));
            let message = super::message_view(&ctx, error);
            let notice=notice.render_value(bind!(ctx,|m|match m{Some(m)=>dom!{<p role="status" class="t-meta" data-testid="server-notice">{ctx.prefs.text(m)}</p>},None=>dom!{<span/>}}));
            dom! {
                <section data-settings="server" class="space-y-4">
                    <h2 class="text-lg font-bold">{ctx.prefs.text(Msg::SettingsServer)}</h2>
                    <button type="button" name="refresh-server" class={super::BUTTON} on_click={refresh} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerRefresh)}</button>
                    {message}{notice}{content}
                </section>
            }
        }),
    )
}

fn body(
    ctx: &Ctx,
    s: &Settings,
    revision: Signal<u32>,
    busy: Signal<bool>,
    error: Signal<Option<UiError>>,
    notice: Signal<Option<Msg>>,
) -> DomNode {
    let update = Signal::new(s.update_checks_enabled);
    let enabled = Signal::new(s.fanart_enabled);
    let key = Signal::new(String::new());
    let clear = Signal::new(false);
    let has_key = s.has_fanart_api_key;
    let public = load(bind!(ctx, async move {
        ctx.client
            .get::<Public>("/api/system-settings/public-config")
            .await
    }));
    let public = resource_view(
        &ctx.prefs,
        public,
        bind!(ctx, |p: Rc<Public>| {
            let value = if p.public_url.is_empty() {
                ctx.prefs.now(Msg::ServerNotReported)
            } else {
                p.public_url.clone()
            };
            dom! {<p data-testid="server-public-url" class="text-sm break-all">{value}</p>}
        }),
    );
    let root = match &s.library_root {
        Some(path) => {
            dom! {<p data-testid="server-library-root" class="text-sm break-all">{path.clone()}</p>}
        }
        None => {
            dom! {<p data-testid="server-library-root" class="text-sm">{ctx.prefs.text(Msg::ServerNotReported)}</p>}
        }
    };
    let save: Rc<dyn Fn(Value)> = Rc::new(bind!(
        ctx,
        revision,
        busy,
        error,
        notice,
        key,
        |body: Value| {
            if vertigo::transaction(|c| busy.get(c)) {
                return;
            }
            busy.set(true);
            error.set(None);
            notice.set(None);
            get_driver().spawn(bind!(ctx, revision, busy, error, notice, key, async move {
                // The POST response has only the base system fields: always refetch GET, never
                // deserialize it as the full settings or claim the credential was returned.
                let result = ctx
                    .client
                    .post::<_, Value>("/api/system-settings", &body)
                    .await;
                key.set(String::new());
                busy.set(false);
                match result {
                    Ok(_) => {
                        notice.set(Some(Msg::ServerSavedReload));
                        revision.change(|n| *n += 1);
                    }
                    Err(e) => {
                        if e.status.is_none_or(|s| s >= 500) {
                            notice.set(Some(Msg::ServerUnknownWrite));
                        }
                        error.set(Some(UiError::Server(e.message)));
                    }
                }
            }));
        }
    ));
    let save_updates = bind!(save, update, |_| save(
        json!({"updateChecksEnabled":vertigo::transaction(|c|update.get(c))})
    ));
    let update_pressed = update.map(|on| on.to_string());
    let toggle_update = bind!(update, busy, |_| {
        if !vertigo::transaction(|c| busy.get(c)) {
            update.change(|v| *v = !*v);
        }
    });
    let fanart_pressed = enabled.map(|on| on.to_string());
    let toggle_enabled = bind!(enabled, busy, notice, |_| {
        if !vertigo::transaction(|c| busy.get(c)) {
            enabled.change(|v| *v = !*v);
            notice.set(None);
        }
    });
    let clear_pressed = clear.map(|on| on.to_string());
    let toggle_clear = bind!(clear, key, busy, notice, error, |_| {
        if !vertigo::transaction(|c| busy.get(c)) {
            clear.change(|v| *v = !*v);
            key.set(String::new());
            notice.set(None);
            error.set(None);
        }
    });
    let key_disabled = Computed::from(bind!(busy, clear, |c| { busy.get(c) || clear.get(c) }));
    let type_key = bind!(key, notice, error, |value: String| {
        key.set(value);
        notice.set(None);
        error.set(None);
    });
    let save_fanart = bind!(save, enabled, key, clear, error, |_| {
        let body =
            vertigo::transaction(|c| fanart_patch(enabled.get(c), &key.get(c), clear.get(c)));
        match body {
            Ok(body) => save(body),
            Err(e) => error.set(Some(UiError::Msg(e))),
        }
    });
    let test_disabled = Computed::from(bind!(key, clear, busy, |c| {
        busy.get(c) || clear.get(c) || (!has_key && key.get(c).trim().is_empty())
    }));
    let test_label = key.map(|value| {
        if value.trim().is_empty() {
            Msg::ServerTestStored
        } else {
            Msg::ServerTestDraft
        }
    });
    let test_label = Computed::from(bind!(test_label, ctx, |c| test_label
        .get(c)
        .text(ctx.prefs.locale.get(c))
        .to_owned()));
    let test = bind!(ctx, key, clear, busy, error, notice, |_| {
        if vertigo::transaction(|c| busy.get(c) || clear.get(c)) {
            return;
        }
        let body = match fanart_patch(false, &vertigo::transaction(|c| key.get(c)), false) {
            Ok(mut body) => {
                body.as_object_mut().map(|o| o.remove("fanartEnabled"));
                body
            }
            Err(e) => {
                error.set(Some(UiError::Msg(e)));
                return;
            }
        };
        let draft = body.get("fanartApiKey").is_some();
        busy.set(true);
        error.set(None);
        notice.set(None);
        get_driver().spawn(bind!(ctx, busy, error, notice, async move {
            match ctx
                .client
                .post::<_, Probe>("/api/system-settings/test-fanart", &body)
                .await
            {
                Ok(p) if p.success => notice.set(Some(if draft {
                    Msg::ServerDraftOk
                } else {
                    Msg::ServerStoredOk
                })),
                Ok(_) => error.set(Some(UiError::Msg(Msg::ServerProbeFailed))),
                Err(e) => error.set(Some(UiError::Server(e.message))),
            }
            busy.set(false);
        }));
    });
    let key_state = ctx.prefs.text(if has_key {
        Msg::ServerKeyPresent
    } else {
        Msg::ServerKeyAbsent
    });
    dom! {
        <div class="space-y-6" data-testid="server-settings-loaded" data-has-fanart-key={has_key.to_string()} data-updates-enabled={s.update_checks_enabled.to_string()}>
            <section class="space-y-2 rounded-lg border border-white/10 p-4">
                <h3 class="font-semibold">{ctx.prefs.text(Msg::ServerAddress)}</h3>{public}
                <h3 class="font-semibold">{ctx.prefs.text(Msg::ServerStorage)}</h3>{root}
                <p class="t-meta">{ctx.prefs.text(Msg::ServerReadOnlyHint)}</p>
            </section>
            <section class="space-y-3 rounded-lg border border-white/10 p-4">
                <h3 class="font-semibold">{ctx.prefs.text(Msg::ServerUpdates)}</h3><p class="t-meta">{ctx.prefs.text(Msg::ServerUpdatesHint)}</p>
                <div class="flex flex-wrap gap-2">
                    <button type="button" name="toggle-update-checks" class={super::BUTTON} aria-pressed={update_pressed} on_click={toggle_update} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerUpdatesToggle)}</button>
                    <button type="button" name="save-update-checks" class={super::BUTTON} on_click={save_updates} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerSave)}</button>
                </div>
            </section>
            <section class="space-y-3 rounded-lg border border-white/10 p-4" data-testid="fanart-settings">
                <h3 class="font-semibold">"Fanart.tv"</h3><p class="t-meta">{ctx.prefs.text(Msg::ServerFanartHint)}</p><p class="text-sm">{key_state}</p>
                <button type="button" name="toggle-fanart" class={super::BUTTON} aria-pressed={fanart_pressed} on_click={toggle_enabled} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerFanartEnable)}</button>
                <label class="block text-sm">{ctx.prefs.text(Msg::ServerFanartKey)}
                    <input type="password" name="fanart-key" autocomplete="new-password" value={key.clone()} on_input={type_key} class={super::FIELD} disabled={flag(key_disabled)} />
                </label>
                <div class="flex flex-wrap gap-2">
                    <button type="button" name="clear-fanart-key" class={super::BUTTON} aria-pressed={clear_pressed} on_click={toggle_clear} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerClearKey)}</button>
                    <button type="button" name="test-fanart" class={super::BUTTON} on_click={test} disabled={flag(test_disabled)}>{test_label}</button>
                    <button type="button" name="save-fanart" class={super::BUTTON} on_click={save_fanart} disabled={flag(busy.to_computed())}>{ctx.prefs.text(Msg::ServerSave)}</button>
                </div>
            </section>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fanart_patch_keeps_blank_keys_and_requires_explicit_clear() {
        assert_eq!(
            fanart_patch(true, "  ", false).unwrap(),
            json!({"fanartEnabled":true})
        );
        assert_eq!(
            fanart_patch(false, " new-key ", false).unwrap(),
            json!({"fanartEnabled":false,"fanartApiKey":"new-key"})
        );
        assert_eq!(
            fanart_patch(false, "ignored", true).unwrap(),
            json!({"fanartEnabled":false,"fanartApiKey":null})
        );
        assert!(fanart_patch(true, &"ż".repeat(200), false).is_ok());
        assert!(fanart_patch(true, &"ż".repeat(201), false).is_err());
    }
}
