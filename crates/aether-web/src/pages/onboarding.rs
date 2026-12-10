//! First run, upstream `app/onboarding` in two steps. `/setup`: create the first admin account (only while the
//! backend reports no account) and sign in. `/onboarding`: the optional integrations (the server's Soulseek
//! connection, the same section as Settings), then mark onboarding complete and open the library. Upstream's
//! Lidarr step waits for M7 and its Audiobookshelf step is out of scope (owner, 2026-11-27).

use aether_api_types::auth::{Credentials, RegisterResponse};
use aether_api_types::onboarding::OnboardingStatus;
use serde_json::Value as Json;
use vertigo::{DomNode, Resource, Value, bind, dom, get_driver};

use crate::api::client::load;
use crate::brand::PRODUCT_NAME;
use crate::i18n::{Msg, UiError};
use crate::route::Route;
use crate::shell::aether_mark;
use crate::ui::{BTN_PRIMARY, Ctx, LABEL, flag};

const BTN_QUIET: &str = "inline-flex items-center justify-center rounded-lg min-h-12 px-6 text-sm font-medium text-[var(--text-secondary)] transition-colors hover:bg-white/5 hover:text-white disabled:opacity-50";

/// Mirrors the backend's rules (3-50 character username, 6+ character password) so the common
/// mistakes are caught without a round trip; the backend's own message wins for anything else.
pub fn validate(username: &str, password: &str, confirm: &str) -> Result<Credentials, Msg> {
    let username = username.trim();
    if !(3..=50).contains(&username.chars().count()) {
        return Err(Msg::UsernameLength);
    }
    if !aether_api_types::auth::password_length_ok(password) {
        return Err(Msg::PasswordLength);
    }
    if password != confirm {
        return Err(Msg::PasswordsDoNotMatch);
    }
    Ok(Credentials {
        username: username.to_owned(),
        password: password.to_owned(),
        token: None,
    })
}

pub fn render(ctx: &Ctx) -> DomNode {
    let status = load(bind!(ctx, async move {
        ctx.client
            .get::<OnboardingStatus>("/api/onboarding/status")
            .await
    }));
    status.render_value(bind!(ctx, |state| match state {
        Resource::Loading => dom! { <p class="min-h-screen flex items-center justify-center text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
        Resource::Error(message) => dom! { <p class="min-h-screen flex items-center justify-center text-sm text-danger-light">{message}</p> },
        Resource::Ready(s) if s.has_account => {
            // An admin exists already: registration happens elsewhere, sign in instead.
            let router = ctx.router.clone();
            get_driver().spawn(async move { router.set(Route::Login) });
            dom! { <p class="min-h-screen flex items-center justify-center text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::AccountExistsRedirecting)}</p> }
        }
        Resource::Ready(_) => form(&ctx),
    }))
}

fn form(ctx: &Ctx) -> DomNode {
    let username = Value::new(String::new());
    let password = Value::new(String::new());
    let confirm = Value::new(String::new());
    let error: Value<Option<UiError>> = Value::new(None);
    let busy = Value::new(false);

    let submit = bind!(ctx, username, password, confirm, error, busy, || {
        let creds = match validate(
            &vertigo::transaction(|c| username.get(c)),
            &vertigo::transaction(|c| password.get(c)),
            &vertigo::transaction(|c| confirm.get(c)),
        ) {
            Ok(c) => c,
            Err(message) => {
                error.set(Some(UiError::Msg(message)));
                return;
            }
        };
        error.set(None);
        busy.set(true);
        get_driver().spawn(bind!(ctx, error, busy, async move {
            match ctx
                .client
                .post::<_, RegisterResponse>("/api/onboarding/register", &creds)
                .await
            {
                // Signed in, `/setup` goes on to `/onboarding` (the route guard), which completes setup.
                Ok(done) => ctx.session.sign_in(&done.token),
                Err(err) => error.set(Some(UiError::Server(err.message))),
            }
            busy.set(false);
        }));
    });

    let error_view = error.render_value(bind!(ctx, |e| match e {
        Some(e) => dom! {
            <div role="alert" class="p-3 rounded-lg bg-danger/10 border border-danger/30 text-sm text-danger-light">{ctx.prefs.format(move |l| e.text(l))}</div>
        },
        None => dom! { <span /> },
    }));
    let t = |m: Msg| ctx.prefs.text(m);
    let input = "w-full px-4 py-3 bg-white/5 border border-white/10 rounded-lg text-white placeholder:text-[var(--text-muted)] focus:outline-none focus:ring-2 focus:ring-brand/30 focus:border-transparent transition-all";

    dom! {
        <div class="min-h-screen relative overflow-hidden">
            <div class="absolute inset-0 bg-black">
                <div class="absolute inset-0 bg-gradient-to-br from-brand/5 via-transparent to-transparent"></div>
            </div>
            <div class="relative z-(--z-raised) min-h-screen flex items-center justify-center p-6">
                <div class="w-full max-w-4xl">
                    <div class="text-center mb-8">
                        <div class="inline-flex items-center gap-4 mb-4">
                            <div class="relative">
                                <div class="absolute inset-0 bg-white/10 blur-xl rounded-full"></div>
                                {aether_mark(48, "aether-mark inline-block shrink-0 relative z-(--z-raised)")}
                            </div>
                            <h1 class="text-4xl font-bold text-white">{PRODUCT_NAME}</h1>
                        </div>
                        <p class="text-[var(--text-secondary)] text-lg">{t(Msg::SetupTagline)}</p>
                    </div>
                    {steps(ctx, 1)}
                    <div class="bg-(--bg-secondary)/90 rounded-lg border border-white/10 overflow-hidden">
                        <div class="p-6 md:p-8">
                            <div class="space-y-6">
                                <div>
                                    <h2 class="text-2xl font-bold text-white mb-1">{t(Msg::CreateAdminAccount)}</h2>
                                    <p class="text-[var(--text-secondary)]">{ctx.prefs.format(|l| crate::i18n::owner_account_intro(l, PRODUCT_NAME))}</p>
                                </div>
                                <form class="space-y-4 mt-8" on_submit={submit}>
                                    <div>
                                        <label for="username" class={LABEL}>{t(Msg::Username)}</label>
                                        <input id="username" type="text" name="username" placeholder={t(Msg::ChooseUsername)} autocomplete="username"
                                            class={input} value={username.clone()} on_input={bind!(username, |v: String| username.set(v))} />
                                    </div>
                                    <div>
                                        <label for="password" class={LABEL}>{t(Msg::Password)}</label>
                                        <input id="password" type="password" name="password" placeholder={t(Msg::PasswordLengthHint)} autocomplete="new-password"
                                            class={input} value={password.clone()} on_input={bind!(password, |v: String| password.set(v))} />
                                    </div>
                                    <div>
                                        <label for="confirmPassword" class={LABEL}>{t(Msg::ConfirmPassword)}</label>
                                        <input id="confirmPassword" type="password" name="confirm" placeholder={t(Msg::ConfirmPasswordPlaceholder)} autocomplete="new-password"
                                            class={input} value={confirm.clone()} on_input={bind!(confirm, |v: String| confirm.set(v))} />
                                    </div>
                                    {error_view}
                                    <button type="submit" class={format!("{BTN_PRIMARY} w-full mt-8")} disabled={flag(busy.to_computed())}>{t(Msg::Continue)}</button>
                                </form>
                            </div>
                        </div>
                    </div>
                    <p class="text-center text-[var(--text-muted)] text-sm mt-6">{ctx.prefs.format(crate::brand::footer)}</p>
                </div>
            </div>
        </div>
    }
}

/// The two-step indicator above the card (upstream's numbered steps): the current one lit, done ones ticked.
fn steps(ctx: &Ctx, current: u8) -> DomNode {
    let step = |n: u8, label: Msg| {
        let (dot, text) = if n < current {
            (
                "flex h-7 w-7 items-center justify-center rounded-full bg-brand text-black",
                "text-[var(--text-secondary)]",
            )
        } else if n == current {
            (
                "flex h-7 w-7 items-center justify-center rounded-full border-2 border-brand text-white",
                "text-white",
            )
        } else {
            (
                "flex h-7 w-7 items-center justify-center rounded-full border border-white/20 text-[var(--text-muted)]",
                "text-[var(--text-muted)]",
            )
        };
        let mark = if n < current {
            crate::icons::icon("check", "h-4 w-4")
        } else {
            dom! { <span class="text-xs font-semibold">{n.to_string()}</span> }
        };
        let current_attr = crate::ui::flag_now(n == current);
        dom! {
            <li class="flex items-center gap-2" aria-current={current_attr}>
                <span class={dot}>{mark}</span>
                <span class={format!("text-sm font-medium {text}")}>{ctx.prefs.text(label)}</span>
            </li>
        }
    };
    dom! {
        <ol data-testid="onboarding-steps" class="mb-6 flex items-center justify-center gap-6">
            {step(1, Msg::StepAccount)}
            <li aria-hidden="true" class="h-px w-10 bg-white/15"></li>
            {step(2, Msg::StepIntegrations)}
        </ol>
    }
}

/// `/onboarding`: step 2. Only an account still owing onboarding sees it; a finished one goes home.
pub fn integrations(ctx: &Ctx) -> DomNode {
    let status = load(bind!(ctx, async move {
        ctx.client
            .get::<OnboardingStatus>("/api/onboarding/status")
            .await
    }));
    status.render_value(bind!(ctx, |state| match state {
        Resource::Loading => dom! { <p class="min-h-screen flex items-center justify-center text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
        Resource::Error(message) => dom! { <p class="min-h-screen flex items-center justify-center text-sm text-danger-light">{message}</p> },
        Resource::Ready(s) if !s.needs_onboarding => {
            let router = ctx.router.clone();
            get_driver().spawn(async move { router.set(Route::Home) });
            dom! { <p class="min-h-screen" /> }
        }
        Resource::Ready(_) => integrations_step(&ctx),
    }))
}

fn integrations_step(ctx: &Ctx) -> DomNode {
    let busy = Value::new(false);
    let error: Value<Option<UiError>> = Value::new(None);
    // Skip and Finish both close setup: the Soulseek section saves on its own.
    let finish = bind!(ctx, busy, error, |_| {
        if vertigo::transaction(|c| busy.get(c)) {
            return;
        }
        busy.set(true);
        error.set(None);
        get_driver().spawn(bind!(ctx, busy, error, async move {
            match ctx
                .client
                .post_empty::<Json>("/api/onboarding/complete")
                .await
            {
                // Upstream: the first library scan follows (`/sync`).
                Ok(_) => ctx.router.set(Route::Sync),
                Err(err) => error.set(Some(UiError::Server(err.message))),
            }
            busy.set(false);
        }));
    });
    let error_view = error.render_value(bind!(ctx, |e| match e {
        Some(e) => dom! {
            <div role="alert" class="p-3 rounded-lg bg-danger/10 border border-danger/30 text-sm text-danger-light">{ctx.prefs.format(move |l| e.text(l))}</div>
        },
        None => dom! { <span /> },
    }));
    let t = |m: Msg| ctx.prefs.text(m);
    dom! {
        <div class="min-h-screen relative overflow-hidden">
            <div class="absolute inset-0 bg-black">
                <div class="absolute inset-0 bg-gradient-to-br from-brand/5 via-transparent to-transparent"></div>
            </div>
            <div class="relative z-(--z-raised) min-h-screen flex items-center justify-center p-6">
                <div class="w-full max-w-4xl" data-testid="onboarding-integrations">
                    <div class="text-center mb-6">
                        <div class="inline-flex items-center gap-4 mb-4">
                            {aether_mark(40, "aether-mark inline-block shrink-0")}
                            <h1 class="text-3xl font-bold text-white">{PRODUCT_NAME}</h1>
                        </div>
                    </div>
                    {steps(ctx, 2)}
                    <div class="bg-(--bg-secondary)/90 rounded-lg border border-white/10 overflow-hidden">
                        <div class="p-6 md:p-8 space-y-6">
                            <div>
                                <h2 class="text-2xl font-bold text-white mb-1">{t(Msg::IntegrationsTitle)}</h2>
                                <p class="text-[var(--text-secondary)]">{t(Msg::IntegrationsIntro)}</p>
                            </div>
                            {crate::pages::settings::soulseek::render(ctx)}
                            {error_view}
                            <div class="flex flex-wrap items-center justify-end gap-3 border-t border-white/10 pt-6">
                                <button type="button" data-testid="onboarding-skip" class={BTN_QUIET} disabled={flag(busy.to_computed())} on_click={finish.clone()}>{t(Msg::SkipForNow)}</button>
                                <button type="button" data-testid="onboarding-finish" class={BTN_PRIMARY} disabled={flag(busy.to_computed())} on_click={finish}>{t(Msg::FinishSetup)}</button>
                            </div>
                        </div>
                    </div>
                </div>
            </div>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrors_the_backend_rules() {
        assert!(validate("ab", "secret12", "secret12").is_err());
        assert!(validate("admin", "seven77", "seven77").is_err());
        assert!(validate("admin", &"x".repeat(257), &"x".repeat(257)).is_err());
        assert_eq!(
            validate("admin", "secret12", "other").unwrap_err(),
            Msg::PasswordsDoNotMatch
        );
        assert_eq!(
            validate(" admin ", "secret12", "secret12")
                .unwrap()
                .username,
            "admin"
        );
    }

    #[test]
    fn length_counts_characters_not_bytes() {
        // Three characters, six bytes; eight characters, sixteen bytes.
        assert!(validate("żół", "secret12", "secret12").is_ok());
        assert!(validate("admin", "żółćźęąś", "żółćźęąś").is_ok());
    }
}
