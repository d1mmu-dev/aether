//! `/login`: username + password, `POST /api/auth/login`. A rejected sign-in (401) is shown as a localized
//! message; any other backend error message is shown verbatim. For an account with 2FA on, the
//! server asks for a code and the form shows a third field for it (D-391).

use aether_api_types::auth::{Credentials, LoginReply};
use aether_api_types::onboarding::OnboardingStatus;
use vertigo::{DomNode, Resource, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::brand::PRODUCT_NAME;
use crate::i18n::{Msg, UiError};
use crate::route::Route;
use crate::shell::aether_mark;
use crate::ui::{BTN_PRIMARY, Ctx, INPUT, LABEL, flag};

/// The form's input check; the server stays the authority (its message is shown for anything else).
/// `code` is `None` until the server asks for one; then it must not be empty.
pub fn validate(username: &str, password: &str, code: Option<&str>) -> Result<Credentials, Msg> {
    let username = username.trim();
    if username.is_empty() || password.is_empty() {
        return Err(Msg::LoginFieldsRequired);
    }
    let token = match code.map(str::trim) {
        Some("") => return Err(Msg::TwoFactorCodeRequired),
        other => other.map(str::to_owned),
    };
    Ok(Credentials {
        username: username.to_owned(),
        password: password.to_owned(),
        token,
    })
}

pub fn render(ctx: &Ctx) -> DomNode {
    let username = Value::new(String::new());
    let password = Value::new(String::new());
    let code = Value::new(String::new());
    let needs_code = Value::new(false);
    let error: Value<Option<UiError>> = Value::new(None);
    let busy = Value::new(false);

    let submit = bind!(
        ctx,
        username,
        password,
        code,
        needs_code,
        error,
        busy,
        || {
            let asked = vertigo::transaction(|c| needs_code.get(c));
            let creds = match validate(
                &vertigo::transaction(|c| username.get(c)),
                &vertigo::transaction(|c| password.get(c)),
                asked
                    .then(|| vertigo::transaction(|c| code.get(c)))
                    .as_deref(),
            ) {
                Ok(c) => c,
                Err(message) => {
                    error.set(Some(UiError::Msg(message)));
                    return;
                }
            };
            error.set(None);
            busy.set(true);
            get_driver().spawn(bind!(ctx, needs_code, error, busy, async move {
                match ctx
                    .client
                    .post::<_, LoginReply>("/api/auth/login", &creds)
                    .await
                {
                    Ok(LoginReply::CodeNeeded(_)) => needs_code.set(true),
                    Ok(LoginReply::SignedIn(done)) => {
                        // Do not expose a signed-in shell until the profile count is known.
                        let client = crate::api::client::ApiClient::new(
                            Value::new(Some(done.token.clone())).to_computed(),
                            || {},
                        );
                        match crate::api::profiles::list(&client).await {
                            Ok(profiles) => {
                                ctx.client.retire();
                                ctx.player.stop();
                                if let Some(profile) = done.profile.as_ref() {
                                    ctx.session.remember_profile(profile);
                                }
                                let url = crate::auth::login_destination(profiles.profiles.len())
                                    .to_string();
                                ctx.session.replace_pair(&done.token, &done.refresh_token);
                                vertigo::js! { window.location.replace(url) };
                            }
                            Err(err) => error.set(Some(UiError::Server(err.message))),
                        }
                    }
                    Err(err) if asked && err.status == Some(401) => {
                        error.set(Some(UiError::Msg(Msg::InvalidTwoFactorCode)))
                    }
                    Err(err) => error.set(Some(UiError::sign_in(err.status, err.message))),
                }
                busy.set(false);
            }));
        }
    );

    // First run (no account yet): the only useful page is /setup.
    let status = load(bind!(ctx, async move {
        ctx.client
            .get::<OnboardingStatus>("/api/onboarding/status")
            .await
    }));
    let first_run = status.render_value(bind!(ctx, |state| {
        if let Resource::Ready(s) = state
            && s.needs_onboarding
            && !s.has_account
        {
            let router = ctx.router.clone();
            get_driver().spawn(async move { router.set(Route::Setup) });
        }
        dom! { <span class="hidden" /> }
    }));

    let error_view = error.render_value(bind!(ctx, |e| match e {
        Some(e) => dom! {
            <div role="alert" class="p-3 rounded-lg bg-danger/10 border border-danger/30 text-sm text-danger-light">{ctx.prefs.format(move |l| e.text(l))}</div>
        },
        None => dom! { <span class="hidden" /> },
    }));
    let disabled = busy.to_computed();
    // Only when registration is open; nothing while loading, on an error or when it is closed (the legacy page
    // shows nothing either), so the card does not change height when the status arrives.
    let setup_hint = status.render_value(bind!(ctx, |state| match state {
        Resource::Ready(s) if s.registration_open => dom! {
            <a class="block mt-4 text-center text-sm text-[var(--text-secondary)] hover:text-white" href={Route::Setup.to_string()}>{ctx.prefs.text(Msg::CreateAnAccount)}</a>
        },
        _ => dom! { <span class="hidden" /> },
    }));
    let code_field = needs_code.render_value(bind!(ctx, code, |asked| {
        if !asked {
            return dom! { <span class="hidden" /> };
        }
        let t = |m: Msg| ctx.prefs.text(m);
        dom! {
            <div>
                <label for="two-factor-code" class={LABEL}>{t(Msg::TwoFactorCode)}</label>
                <input id="two-factor-code" type="text" name="code" inputmode="text" autocomplete="one-time-code"
                    autocapitalize="none" autofocus="true" class={format!("{INPUT} ")}
                    value={code.clone()} on_input={bind!(code, |v: String| code.set(v))} />
                <p class="text-xs text-[var(--text-muted)] mt-1">{t(Msg::TwoFactorCodeHint)}</p>
            </div>
        }
    }));
    let t = |m: Msg| ctx.prefs.text(m);

    dom! {
        <div class="min-h-screen w-full relative overflow-hidden">
            <div class="absolute inset-0 bg-black">
                <div class="absolute inset-0 bg-gradient-to-br from-brand/5 via-transparent to-transparent"></div>
                <div class="opacity-[0.08]">
                    <div class="fixed inset-0 pointer-events-none z-0 overflow-hidden">
                        <div class="absolute inset-0 bg-gradient-to-t to-transparent" style="background-image: linear-gradient(to top, rgba(139, 175, 209, 0.15), rgba(139, 175, 209, 0.05), transparent);"></div>
                        <div class="absolute inset-0 bg-gradient-to-t from-black/40 via-black/10 to-transparent"></div>
                    </div>
                </div>
            </div>
            <div class="relative z-(--z-raised) min-h-screen flex items-center justify-center p-4">
                <div class="w-full max-w-md">
                    <div class="flex items-center justify-center mb-8">
                        <div class="relative flex gap-3 items-center group">
                            <div class="relative">
                                <div class="absolute inset-0 bg-white/10 blur-xl rounded-full group-hover:bg-white/20 transition-all duration-300"></div>
                                {aether_mark(40, "aether-mark inline-block shrink-0 relative z-(--z-raised)")}
                            </div>
                            <span class="text-3xl font-bold text-white">{PRODUCT_NAME}</span>
                        </div>
                    </div>
                    <div class="bg-(--bg-secondary)/90 rounded-lg p-6 md:p-8 border border-white/10 animate-rise transition-shadow duration-200">
                        <h1 class="text-2xl font-bold text-white mb-1 text-center">{t(Msg::WelcomeBack)}</h1>
                        <p class="text-[var(--text-secondary)] text-center mb-8">{ctx.prefs.format(|l| crate::i18n::sign_in_to(l, PRODUCT_NAME))}</p>
                        <form class="space-y-4" on_submit={submit}>
                            <div>
                                <label for="username" class={LABEL}>{t(Msg::Username)}</label>
                                <input id="username" type="text" name="username" placeholder={t(Msg::UsernamePlaceholder)} autocomplete="username"
                                    autocapitalize="none" class={format!("{INPUT} ")}
                                    value={username.clone()} on_input={bind!(username, |v: String| username.set(v))} />
                            </div>
                            <div>
                                <label for="password" class={LABEL}>{t(Msg::Password)}</label>
                                <input id="password" type="password" name="password" placeholder={t(Msg::PasswordPlaceholder)} autocomplete="current-password"
                                    autocapitalize="none" class={format!("{INPUT} ")}
                                    value={password.clone()} on_input={bind!(password, |v: String| password.set(v))} />
                            </div>
                            {code_field}
                            {error_view}
                            <button type="submit" class={format!("{BTN_PRIMARY} w-full")} disabled={flag(disabled)}>{t(Msg::SignIn)}</button>
                        </form>
                        {first_run}
                        {setup_hint}
                    </div>
                    <p class="text-center text-[var(--text-muted)] text-sm mt-6">{ctx.prefs.format(crate::brand::footer)}</p>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_fields_are_rejected_before_any_request() {
        assert_eq!(
            validate("", "x", None).unwrap_err(),
            Msg::LoginFieldsRequired
        );
        assert!(validate("  ", "x", None).is_err());
        assert!(validate("a", "", None).is_err());
        assert_eq!(
            validate("a", "b", Some(" ")).unwrap_err(),
            Msg::TwoFactorCodeRequired
        );
    }

    #[test]
    fn username_is_trimmed_password_is_not() {
        let c = validate("  admin ", " p w ", None).unwrap();
        assert_eq!(c.username, "admin");
        assert_eq!(c.password, " p w ");
        assert_eq!(c.token, None);
        assert_eq!(
            validate("a", "b", Some(" 123456 "))
                .unwrap()
                .token
                .as_deref(),
            Some("123456")
        );
    }
}
