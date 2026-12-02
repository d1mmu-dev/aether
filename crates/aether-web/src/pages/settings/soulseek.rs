//! The server's slskd connection (M7 Task 5). Shown only to an administrator on the main profile;
//! nothing is requested for anyone else (the routes are admin-only too).
//!
//! D-306: the section leads with the Soulseek network state and Connect/Disconnect
//! (`soulseek_network.rs`); the engine address and API key below are the advanced part, folded
//! away once slskd is set up. The Soulseek account form (`soulseek_account.rs`, D-307) sits between them.
//!
//! The typed API key stays in this section's memory: a password field, never put into storage, a URL,
//! a toast or a log. After a save the stored state is read back, because the server may have removed
//! the old key (a different address without a fresh key) and its POST reply does not say so.
use super::soulseek_account::{self as account, AccountCard};
use super::soulseek_network::{self as network, NetCard};
use super::{BUTTON, FIELD, message_view};
use crate::api::system_settings::{self as api, SlskdForm, SlskdSaved};
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag};
use aether_api_types::auth::MeResponse;
use std::rc::Rc;
use vertigo::{Computed, DomNode, Resource, Value, bind, dom, get_driver, transaction};

/// Whether the section exists for this account: admin role AND the main profile, never while unknown.
pub(super) fn visible(me: &Resource<Rc<MeResponse>>) -> bool {
    matches!(me, Resource::Ready(me) if crate::auth::is_admin(me))
}

pub(super) fn section(ctx: &Ctx, me: Computed<Resource<Rc<MeResponse>>>) -> DomNode {
    me.map(|me| visible(&me))
        .render_value(bind!(ctx, |shown: bool| if shown {
            render(&ctx)
        } else {
            dom! { <span class="hidden" /> }
        }))
}

#[derive(Clone)]
struct State {
    /// The stored state as last read; `None` until read (or when a re-read failed).
    saved: Value<Option<SlskdSaved>>,
    load_error: Value<Option<String>>,
    enabled: Value<bool>,
    url: Value<String>,
    key: Value<String>,
    clear_key: Value<bool>,
    /// One request at a time: the initial read, a save (+ re-read) or a test.
    busy: Value<bool>,
    error: Value<Option<UiError>>,
    done: Value<Option<Msg>>,
    /// The network card above the form: re-read after a save (the generation may have changed).
    net: NetCard,
    /// The account card (D-307): re-read after a save too (editability follows the address/key).
    account: AccountCard,
}

impl State {
    fn form(&self) -> SlskdForm {
        transaction(|c| SlskdForm {
            enabled: self.enabled.get(c),
            url: self.url.get(c),
            key: self.key.get(c),
            clear_key: self.clear_key.get(c),
        })
    }

    fn apply(&self, saved: SlskdSaved) {
        let form = SlskdForm::from_saved(&saved);
        self.enabled.set(form.enabled);
        self.url.set(form.url);
        self.key.set(String::new());
        self.clear_key.set(false);
        self.load_error.set(None);
        self.saved.set(Some(saved));
    }

    /// Reads the stored state; on failure the form is withdrawn rather than showing a stale key status.
    async fn reload(&self, ctx: &Ctx) {
        match api::load(&ctx.client).await {
            Ok(saved) => self.apply(saved),
            Err(err) => {
                self.saved.set(None);
                self.key.set(String::new());
                self.load_error.set(Some(err.message));
            }
        }
    }

    fn edited(&self) {
        self.done.set(None);
    }
}

pub(crate) fn render(ctx: &Ctx) -> DomNode {
    let net = NetCard::new(ctx);
    let s = State {
        saved: Value::new(None),
        load_error: Value::new(None),
        enabled: Value::new(false),
        url: Value::new(String::new()),
        key: Value::new(String::new()),
        clear_key: Value::new(false),
        busy: Value::new(true),
        error: Value::new(None),
        done: Value::new(None),
        account: AccountCard::new(ctx, &net),
        net,
    };
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, s, async move {
            s.reload(&ctx).await;
            s.busy.set(false);
        }));
    }
    let body = s
        .saved
        .render_value(bind!(ctx, s, |saved: Option<SlskdSaved>| match saved {
            Some(saved) => form(&ctx, &s, &saved),
            None => unavailable(&ctx, &s),
        }));
    let done = {
        let (done, locale) = (s.done.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| done.get(c).map(|m| m.text(locale.get(c)).to_owned()))
    }
    .render_value(|text| match text {
        Some(text) => dom! { <p role="status" class="text-sm text-success">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
    let open = flag(s.net.unconfigured());
    dom! { <section id="soulseek" data-settings="soulseek" class="space-y-4">
        <h2 class="text-lg font-bold text-white">{ctx.prefs.text(Msg::SectionSoulseek)}</h2>
        <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::SoulseekIntro)}</p>
        {network::card(&s.net)}
        {account::card(&s.account)}
        <details id="slskd-advanced" class="space-y-3" open={open}>
            <summary class="text-sm text-brand cursor-pointer">{ctx.prefs.text(Msg::SlskdAdvanced)}</summary>
            <div class="space-y-3 pt-3">{body}{done}{message_view(ctx, s.error.clone())}</div>
        </details>
    </section> }
}

/// Before the first read, or after a failed one: loading text or the server's error and a retry.
fn unavailable(ctx: &Ctx, s: &State) -> DomNode {
    let retry = bind!(ctx, s, |_| {
        if transaction(|c| s.busy.get(c)) {
            return;
        }
        s.busy.set(true);
        s.error.set(None);
        get_driver().spawn(bind!(ctx, s, async move {
            s.reload(&ctx).await;
            s.busy.set(false);
        }));
    });
    s.load_error.render_value(bind!(ctx, s, retry, |failed: Option<String>| match failed {
        Some(message) => dom! { <div class="space-y-2">
            <p role="alert" class="text-sm text-danger-light">{message}</p>
            <button type="button" class={BUTTON} on_click={retry.clone()} disabled={flag(s.busy.to_computed())}>{ctx.prefs.text(Msg::Retry)}</button>
        </div> },
        None => dom! { <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
    }))
}

fn form(ctx: &Ctx, s: &State, saved: &SlskdSaved) -> DomNode {
    let has_key = saved.has_key;
    let busy = s.busy.to_computed();
    let submit = bind!(ctx, s, || {
        if transaction(|c| s.busy.get(c)) {
            return;
        }
        let form = s.form();
        s.busy.set(true);
        s.error.set(None);
        s.done.set(None);
        get_driver().spawn(bind!(ctx, s, async move {
            match api::save(&ctx.client, &form).await {
                Ok(()) => {
                    s.reload(&ctx).await;
                    s.done.set(Some(Msg::SoulseekSaved));
                    // A save never connects; it may change what the status reads (and its generation).
                    s.net.refresh().await;
                    s.account.refresh().await;
                }
                // The server's message as received; the typed key stays for a corrected retry.
                Err(err) => s.error.set(Some(UiError::Server(err.message))),
            }
            s.busy.set(false);
        }));
    });
    let test = bind!(ctx, s, |_| {
        if transaction(|c| s.busy.get(c)) {
            return;
        }
        s.done.set(None);
        let body = match api::test_body(&s.form()) {
            Ok(body) => body,
            Err(message) => {
                s.error.set(Some(UiError::Msg(message)));
                return;
            }
        };
        s.busy.set(true);
        s.error.set(None);
        get_driver().spawn(bind!(ctx, s, async move {
            match api::test(&ctx.client, &body).await {
                Ok(true) => s.done.set(Some(Msg::SlskdConnected)),
                Ok(false) => s.error.set(Some(UiError::Msg(Msg::SlskdNotConfirmed))),
                Err(err) => s.error.set(Some(UiError::Server(err.message))),
            }
            s.busy.set(false);
        }));
    });

    let toggle = bind!(s, |_| {
        s.edited();
        let now = transaction(|c| s.enabled.get(c));
        s.enabled.set(!now);
    });
    let enabled = s.enabled.to_computed();
    let checked = enabled.map(|v| v.to_string());
    let class = enabled.map(|v| {
        format!(
            "relative inline-flex h-6 w-11 shrink-0 items-center rounded-full transition-colors disabled:opacity-50 {}",
            if v { "bg-brand" } else { "bg-white/15" }
        )
    });
    let knob = enabled.map(|v| {
        format!(
            "inline-block h-5 w-5 rounded-full bg-white transition-transform {}",
            if v {
                "translate-x-5"
            } else {
                "translate-x-0.5"
            }
        )
    });
    let switch = super::row(
        ctx.prefs.text(Msg::SoulseekEnabled),
        dom! { <p class="text-xs tabular-nums text-[var(--text-muted)] mt-0.5">{ctx.prefs.text(Msg::SoulseekEnabledHint)}</p> },
        dom! {
            <button type="button" role="switch" name="soulseek-enabled" aria-label={ctx.prefs.text(Msg::SoulseekEnabled)}
                aria-checked={checked} class={class} on_click={toggle} disabled={flag(busy.clone())}>
                <span class={knob}></span>
            </button>
        },
    );

    let key_status = ctx.prefs.text(if has_key {
        Msg::SlskdKeySaved
    } else {
        Msg::SlskdKeyNotSaved
    });
    let key_placeholder = ctx.prefs.text(if has_key {
        Msg::SlskdKeyKeepPlaceholder
    } else {
        Msg::SlskdKeyNewPlaceholder
    });
    let key_disabled = {
        let (busy, clear) = (s.busy.clone(), s.clear_key.clone());
        Computed::from(move |c| busy.get(c) || clear.get(c))
    };
    let clear = if has_key {
        let press = bind!(s, |_| {
            s.edited();
            let now = !transaction(|c| s.clear_key.get(c));
            if now {
                s.key.set(String::new());
            }
            s.clear_key.set(now);
        });
        let pressed = s.clear_key.map(|v| v.to_string());
        dom! { <button type="button" class={BUTTON} aria-pressed={pressed} on_click={press} disabled={flag(busy.clone())}>{ctx.prefs.text(Msg::ClearSlskdKey)}</button> }
    } else {
        dom! { <span class="hidden" /> }
    };
    let warning = Computed::from(bind!(s, saved, |c| {
        api::drops_saved_key(
            &saved,
            &SlskdForm {
                enabled: false,
                url: s.url.get(c),
                key: s.key.get(c),
                clear_key: s.clear_key.get(c),
            },
        )
    }))
    .render_value(bind!(ctx, |drops: bool| if drops {
        dom! { <p role="status" class="text-xs text-warning">{ctx.prefs.text(Msg::SlskdKeyDroppedOnNewAddress)}</p> }
    } else {
        dom! { <span class="hidden" /> }
    }));

    dom! {
        <form class="space-y-3" on_submit={submit}>
            {switch}
            <label class="block space-y-1.5">
                <span class="text-sm font-medium text-white">{ctx.prefs.text(Msg::SlskdAddress)}</span>
                <input id="slskd-url" type="text" name="slskd-url" inputmode="url" autocomplete="off" spellcheck="false"
                    placeholder={ctx.prefs.text(Msg::SlskdAddressPlaceholder)} class={FIELD} value={s.url.clone()}
                    on_input={bind!(s, |v: String| { s.edited(); s.url.set(v); })} disabled={flag(busy.clone())} />
            </label>
            <label class="block space-y-1.5">
                <span class="text-sm font-medium text-white">{ctx.prefs.text(Msg::SlskdApiKeyLabel)}</span>
                <input id="slskd-api-key" type="password" name="slskd-api-key" autocomplete="new-password" spellcheck="false"
                    placeholder={key_placeholder} class={FIELD} value={s.key.clone()}
                    on_input={bind!(s, |v: String| { s.edited(); s.key.set(v); })} disabled={flag(key_disabled)} />
            </label>
            <p id="slskd-key-status" class="text-xs text-[var(--text-muted)]">{key_status}</p>
            {warning}
            <div class="flex flex-wrap gap-2">
                <button type="submit" class={BUTTON} disabled={flag(busy.clone())}>{ctx.prefs.text(Msg::SaveSoulseek)}</button>
                <button type="button" class={BUTTON} on_click={test} disabled={flag(busy)}>{ctx.prefs.text(Msg::TestSlskdConnection)}</button>
                {clear}
            </div>
        </form>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn me(role: &str, kind: &str, is_main: bool) -> Rc<MeResponse> {
        Rc::new(
            serde_json::from_value(serde_json::json!({
                "id": "00000000-0000-0000-0000-000000000001", "username": "a", "role": role,
                "onboardingComplete": true, "createdAt": "now",
                "profile": {"id": "00000000-0000-0000-0000-000000000001", "name": "a", "kind": kind,
                    "avatar": null, "isMain": is_main, "createdAt": "now"}
            }))
            .unwrap(),
        )
    }

    #[test]
    fn only_the_admins_main_profile_sees_the_section() {
        assert!(visible(&Resource::Ready(me("admin", "main", true))));
        assert!(!visible(&Resource::Ready(me("admin", "standard", false))));
        assert!(!visible(&Resource::Ready(me("admin", "kids", false))));
        assert!(!visible(&Resource::Ready(me("user", "main", true))));
        assert!(!visible(&Resource::Loading));
        assert!(!visible(&Resource::Error("offline".into())));
    }
}
