//! Settings → Account → Two-factor sign-in (D-391): set up with an authenticator app (QR code or
//! the secret as text), recovery codes shown once, a new list or turning it off with the password
//! and a code. The main profile only; the server checks too.

use super::{BUTTON, FIELD, message_view};
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag};
use aether_api_types::auth::{RecoveryCodes, TwoFactorProof, TwoFactorSetup, TwoFactorStatus};
use vertigo::{DomNode, Value, bind, dom, get_driver};

/// What the section shows under its row.
#[derive(Clone, PartialEq)]
enum Panel {
    Closed,
    /// A setup waits for the first code.
    Setup(TwoFactorSetup),
    /// Codes to save, shown once.
    Codes(Vec<String>),
    /// The password and a code, for [`Proof::Off`] or [`Proof::NewCodes`].
    Prove(Proof),
}

#[derive(Clone, Copy, PartialEq)]
enum Proof {
    Off,
    NewCodes,
}

fn load_status(ctx: &Ctx, enabled: Value<Option<bool>>) {
    get_driver().spawn(bind!(ctx, async move {
        if let Ok(s) = ctx
            .client
            .get::<TwoFactorStatus>("/api/auth/2fa/status")
            .await
        {
            enabled.set(Some(s.enabled));
        }
    }));
}

pub(super) fn render(ctx: &Ctx) -> DomNode {
    let enabled: Value<Option<bool>> = Value::new(None);
    let panel = Value::new(Panel::Closed);
    let password = Value::new(String::new());
    let code = Value::new(String::new());
    let error: Value<Option<UiError>> = Value::new(None);
    let busy = Value::new(false);
    if get_driver().is_browser() {
        load_status(ctx, enabled.clone());
    }

    let reset = bind!(password, code, error, || {
        password.set(String::new());
        code.set(String::new());
        error.set(None);
    });
    let open = bind!(panel, reset, |next: Panel| {
        reset();
        panel.set(next);
    });

    let setup = bind!(ctx, panel, busy, error, reset, |_| {
        if vertigo::transaction(|c| busy.get(c)) {
            return;
        }
        reset();
        busy.set(true);
        get_driver().spawn(bind!(ctx, panel, busy, error, async move {
            match ctx
                .client
                .post::<_, TwoFactorSetup>("/api/auth/2fa/setup", &())
                .await
            {
                Ok(s) => panel.set(Panel::Setup(s)),
                Err(err) => error.set(Some(UiError::Server(err.message))),
            }
            busy.set(false);
        }));
    });

    let submit = bind!(ctx, enabled, panel, password, code, error, busy, || {
        if vertigo::transaction(|c| busy.get(c)) {
            return;
        }
        let current = vertigo::transaction(|c| panel.get(c));
        let token = vertigo::transaction(|c| code.get(c)).trim().to_owned();
        let pass = vertigo::transaction(|c| password.get(c));
        let (path, body) = match current {
            // Turning it on needs the password too: a stolen session alone cannot (audit A-3).
            Panel::Setup(_) => (
                "/api/auth/2fa/enable",
                TwoFactorProof {
                    password: Some(pass),
                    token,
                },
            ),
            Panel::Prove(p) => (
                if p == Proof::Off {
                    "/api/auth/2fa/disable"
                } else {
                    "/api/auth/2fa/recovery-codes"
                },
                TwoFactorProof {
                    password: Some(pass),
                    token,
                },
            ),
            _ => return,
        };
        if body.token.is_empty() || body.password.as_deref() == Some("") {
            error.set(Some(UiError::Msg(Msg::TwoFactorFieldsRequired)));
            return;
        }
        error.set(None);
        busy.set(true);
        get_driver().spawn(bind!(
            ctx,
            enabled,
            panel,
            password,
            code,
            error,
            busy,
            async move {
                let answer = if path.ends_with("disable") {
                    ctx.client
                        .post::<_, aether_api_types::playlists::MessageResponse>(path, &body)
                        .await
                        .map(|_| None)
                } else {
                    ctx.client
                        .post::<_, RecoveryCodes>(path, &body)
                        .await
                        .map(Some)
                };
                match answer {
                    Ok(Some(list)) => {
                        // Turning it on ended the other sign-ins; this one goes on with a new token.
                        if let Some(token) = &list.token {
                            ctx.session.sign_in(token);
                        }
                        enabled.set(Some(true));
                        panel.set(Panel::Codes(list.recovery_codes));
                    }
                    Ok(None) => {
                        enabled.set(Some(false));
                        panel.set(Panel::Closed);
                        ctx.notify(ctx.prefs.now(Msg::TwoFactorTurnedOff));
                    }
                    Err(err) => error.set(Some(UiError::Server(err.message))),
                }
                password.set(String::new());
                code.set(String::new());
                busy.set(false);
            }
        ));
    });

    let row = enabled.render_value(bind!(ctx, setup, open, busy, |on: Option<bool>| {
        let Some(on) = on else {
            return dom! { <span /> };
        };
        let t = |m: Msg| ctx.prefs.text(m);
        let state = t(if on { Msg::TwoFactorOn } else { Msg::TwoFactorOff });
        let controls = if on {
            let off = bind!(open, |_| open(Panel::Prove(Proof::Off)));
            let fresh = bind!(open, |_| open(Panel::Prove(Proof::NewCodes)));
            dom! { <div class="flex flex-wrap gap-2">
                <button type="button" name="two-factor-new-codes" class={BUTTON} disabled={flag(busy.to_computed())} on_click={fresh}>{t(Msg::TwoFactorNewCodes)}</button>
                <button type="button" name="two-factor-off" class={BUTTON} disabled={flag(busy.to_computed())} on_click={off}>{t(Msg::TwoFactorTurnOff)}</button>
            </div> }
        } else {
            dom! { <button type="button" name="two-factor-setup" class={BUTTON} disabled={flag(busy.to_computed())} on_click={setup.clone()}>{t(Msg::TwoFactorSetUp)}</button> }
        };
        super::row(
            t(Msg::TwoFactorTitle),
            dom! { <p id="two-factor-state" class="text-xs text-[var(--text-muted)] mt-0.5">{state}</p> },
            controls,
        )
    }));

    let body = panel.render_value(bind!(ctx, panel, password, code, busy, submit, |shown: Panel| {
        let t = |m: Msg| ctx.prefs.text(m);
        let close = bind!(panel, |_| panel.set(Panel::Closed));
        let code_input = dom! {
            <input id="two-factor-code-input" type="text" name="two-factor-code" autocomplete="one-time-code" autocapitalize="none"
                aria-label={t(Msg::TwoFactorCode)} placeholder={t(Msg::TwoFactorCode)} class={FIELD}
                value={code.clone()} on_input={bind!(code, |v: String| code.set(v))} />
        };
        let actions = |label: Msg| dom! { <div class="flex flex-wrap gap-2">
            <button type="submit" class={BUTTON} disabled={flag(busy.to_computed())}>{t(label)}</button>
            <button type="button" class={BUTTON} on_click={close.clone()}>{t(Msg::Cancel)}</button>
        </div> };
        match shown {
            Panel::Closed => dom! { <span class="hidden" /> },
            Panel::Setup(s) => dom! {
                <form id="two-factor-setup" class="py-4 space-y-3 border-t border-b border-white/5" on_submit={submit.clone()}>
                    <p class="text-sm text-[var(--text-secondary)]">{t(Msg::TwoFactorScan)}</p>
                    <img src={s.qr_code} alt={t(Msg::TwoFactorQrAlt)} width="220" height="220" class="rounded-lg bg-white p-2" />
                    <p class="text-xs text-[var(--text-muted)]">{t(Msg::TwoFactorSecretText)}</p>
                    <input id="two-factor-secret" readonly="readonly" spellcheck="false" aria-label={t(Msg::TwoFactorSecretText)} class={FIELD} value={s.secret} />
                    <input type="password" name="two-factor-password" autocomplete="current-password"
                        aria-label={t(Msg::CurrentPassword)} placeholder={t(Msg::CurrentPassword)} class={FIELD}
                        value={password.clone()} on_input={bind!(password, |v: String| password.set(v))} />
                    {code_input}
                    {actions(Msg::TwoFactorEnable)}
                </form>
            },
            Panel::Codes(list) => {
                let items: Vec<DomNode> = list
                    .into_iter()
                    .map(|c| dom! { <li class="font-mono text-sm text-white">{c}</li> })
                    .collect();
                dom! {
                    <div id="two-factor-codes" class="py-4 space-y-3 border-t border-b border-white/5">
                        <p role="status" class="text-sm text-warning">{t(Msg::TwoFactorSaveCodes)}</p>
                        <ul class="grid grid-cols-2 gap-2">{..items}</ul>
                        <button type="button" class={BUTTON} on_click={close}>{t(Msg::TwoFactorCodesSaved)}</button>
                    </div>
                }
            }
            Panel::Prove(p) => dom! {
                <form id="two-factor-prove" class="py-4 space-y-3 border-t border-b border-white/5" on_submit={submit.clone()}>
                    <p class="text-sm text-[var(--text-secondary)]">{t(Msg::TwoFactorProveHint)}</p>
                    <input type="password" name="two-factor-password" autocomplete="current-password"
                        aria-label={t(Msg::CurrentPassword)} placeholder={t(Msg::CurrentPassword)} class={FIELD}
                        value={password.clone()} on_input={bind!(password, |v: String| password.set(v))} />
                    {code_input}
                    {actions(if p == Proof::Off { Msg::TwoFactorTurnOff } else { Msg::TwoFactorNewCodes })}
                </form>
            },
        }
    }));

    dom! {
        <div>
            {row}
            {body}
            {message_view(ctx, error)}
        </div>
    }
}
