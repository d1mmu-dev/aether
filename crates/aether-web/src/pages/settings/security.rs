//! Settings → Account: the profile PIN (audit A-1; main profile only, the server checks too) and
//! signing out everywhere (audit A-2).

use super::{BUTTON, FIELD, message_view};
use crate::api::profiles;
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag};
use aether_api_types::profiles::is_valid_pin;
use vertigo::{DomNode, Value, bind, dom, get_driver};

/// Sets or removes the PIN; the account password confirms either.
pub(super) fn pin(ctx: &Ctx) -> DomNode {
    let has_pin: Value<Option<bool>> = Value::new(None);
    let password = Value::new(String::new());
    let new_pin = Value::new(String::new());
    let error: Value<Option<UiError>> = Value::new(None);
    let busy = Value::new(false);
    if get_driver().is_browser() {
        get_driver().spawn(bind!(ctx, has_pin, async move {
            if let Ok(list) = profiles::list(&ctx.client).await {
                has_pin.set(Some(list.has_pin));
            }
        }));
    }
    let send = bind!(
        ctx,
        has_pin,
        password,
        new_pin,
        error,
        busy,
        |remove: bool| {
            if vertigo::transaction(|c| busy.get(c)) {
                return;
            }
            let pass = vertigo::transaction(|c| password.get(c));
            let pin = (!remove).then(|| vertigo::transaction(|c| new_pin.get(c)).trim().to_owned());
            if pin.as_deref().is_some_and(|p| !is_valid_pin(p)) {
                error.set(Some(UiError::Msg(Msg::ProfilePinInvalid)));
                return;
            }
            if pass.is_empty() {
                error.set(Some(UiError::Msg(Msg::TwoFactorFieldsRequired)));
                return;
            }
            error.set(None);
            busy.set(true);
            get_driver().spawn(bind!(
                ctx,
                has_pin,
                password,
                new_pin,
                error,
                busy,
                async move {
                    match profiles::set_pin(&ctx.client, pass, pin).await {
                        Ok(_) => {
                            has_pin.set(Some(!remove));
                            ctx.notify(ctx.prefs.now(if remove {
                                Msg::ProfilePinRemoved
                            } else {
                                Msg::ProfilePinSaved
                            }));
                        }
                        Err(err) => error.set(Some(UiError::Server(err.message))),
                    }
                    password.set(String::new());
                    new_pin.set(String::new());
                    busy.set(false);
                }
            ));
        }
    );
    let save = bind!(send, || send(false));
    let remove = bind!(send, |_| send(true));
    let t = |m: Msg| ctx.prefs.text(m);
    let remove_button = has_pin.render_value(bind!(ctx, busy, remove, |on: Option<bool>| {
        if on == Some(true) {
            dom! { <button type="button" name="profile-pin-remove" class={BUTTON} disabled={flag(busy.to_computed())} on_click={remove.clone()}>{ctx.prefs.text(Msg::ProfilePinRemove)}</button> }
        } else {
            dom! { <span /> }
        }
    }));
    dom! {
        <form id="profile-pin" class="py-3 space-y-2" on_submit={save}>
            <p class="text-sm text-white">{t(Msg::ProfilePinTitle)}</p>
            <p class="text-xs text-[var(--text-muted)]">{t(Msg::ProfilePinHint)}</p>
            <div class="flex flex-wrap gap-2">
                <input type="password" name="profile-pin-new" inputmode="numeric" autocomplete="off" maxlength="8"
                    aria-label={t(Msg::ProfilePinNew)} placeholder={t(Msg::ProfilePinNew)} class={FIELD}
                    value={new_pin.clone()} on_input={bind!(new_pin, |v: String| new_pin.set(v))} />
                <input type="password" name="profile-pin-password" autocomplete="current-password"
                    aria-label={t(Msg::CurrentPassword)} placeholder={t(Msg::CurrentPassword)} class={FIELD}
                    value={password.clone()} on_input={bind!(password, |v: String| password.set(v))} />
            </div>
            <div class="flex flex-wrap gap-2">
                <button type="submit" name="profile-pin-save" class={BUTTON} disabled={flag(busy.to_computed())}>{t(Msg::ProfilePinSave)}</button>
                {remove_button}
            </div>
            {message_view(ctx, error)}
        </form>
    }
}

/// Ends every sign-in of the account, this one included.
pub(super) fn sign_out_everywhere(ctx: &Ctx) -> DomNode {
    let t = |m: Msg| ctx.prefs.text(m);
    let click = bind!(ctx, |_| ctx.sign_out_everywhere());
    super::row(
        t(Msg::SignOutEverywhere),
        dom! { <p class="text-xs text-[var(--text-muted)] mt-0.5">{t(Msg::SignOutEverywhereHint)}</p> },
        dom! { <button type="button" name="sign-out-everywhere" class={BUTTON} on_click={click}>{t(Msg::SignOutEverywhere)}</button> },
    )
}
