//! The Soulseek network account (M7, D-307): username and password of the managed local slskd,
//! in the normal settings view below the network state.
//!
//! The server says whether the account is editable here and why not. The password field is typed
//! by the administrator only: never prefilled, stored, put into a URL, toast or log, and cleared
//! once a save was answered. A blank password keeps the saved one for the same username. Save is
//! offered only while slskd reports itself fully disconnected with nothing retrying; it writes
//! slskd's configuration and never connects (Connect stays a separate button above). A save is
//! sent once with the settings generation last read; a missing answer is an unknown outcome.
use super::soulseek_network::NetCard;
use super::{BUTTON, FIELD, message_view};
use crate::api::soulseek_account::{self as api, Account, Outcome};
use crate::i18n::{Msg, UiError};
use crate::ui::{Ctx, flag};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

/// The card's state; clones share it.
#[derive(Clone)]
pub(super) struct AccountCard {
    ctx: Ctx,
    /// The network card: its last status decides whether a save is offered.
    net: NetCard,
    view: Value<Option<Account>>,
    read_error: Value<Option<String>>,
    username: Value<String>,
    password: Value<String>,
    busy: Value<bool>,
    done: Value<Vec<Msg>>,
    error: Value<Option<UiError>>,
}

impl AccountCard {
    pub(super) fn new(ctx: &Ctx, net: &NetCard) -> Self {
        let card = AccountCard {
            ctx: ctx.clone(),
            net: net.clone(),
            view: Value::new(None),
            read_error: Value::new(None),
            username: Value::new(String::new()),
            password: Value::new(String::new()),
            busy: Value::new(false),
            done: Value::new(Vec::new()),
            error: Value::new(None),
        };
        if get_driver().is_browser() {
            get_driver().spawn(bind!(card, async move { card.refresh().await }));
        }
        card
    }

    async fn read(&self) {
        match api::load(&self.ctx.client).await {
            Ok(account) => {
                self.net.account_loaded(Some(&account));
                self.username
                    .set(account.username.clone().unwrap_or_default());
                self.read_error.set(None);
                self.view.set(Some(account));
            }
            Err(err) => {
                self.net.account_loaded(None);
                self.view.set(None);
                self.read_error.set(Some(err.message));
            }
        }
    }

    /// Reads the account again unless a request is running.
    pub(super) async fn refresh(&self) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.busy.set(true);
        self.read().await;
        self.busy.set(false);
    }

    fn edited(&self) {
        self.done.set(Vec::new());
    }

    fn submit(&self) {
        let ready = transaction(|c| {
            if self.busy.get(c) {
                return None;
            }
            let account = self.view.get(c)?;
            let network = self.net.view().get(c);
            let (username, password) = (self.username.get(c), self.password.get(c));
            api::can_save(&account, network.as_ref(), &username, &password).then_some((
                account.generation,
                username,
                password,
            ))
        });
        let Some((generation, username, password)) = ready else {
            return;
        };
        self.busy.set(true);
        self.done.set(Vec::new());
        self.error.set(None);
        let card = self.clone();
        get_driver().spawn(async move {
            let outcome = match api::save(&card.ctx.client, generation, &username, &password).await
            {
                Ok(outcome) => Ok(outcome),
                Err(err) => api::failed_save(&err).ok_or(err),
            };
            drop(password);
            // A refused or failed save keeps the typed form for a correction; everything else
            // reads the account again (the file may have changed, whatever the answer).
            let reread = match outcome {
                Ok(Outcome::Saved {
                    applied,
                    durable,
                    busy_after,
                }) => {
                    card.done.set(api::saved_msgs(applied, durable, busy_after));
                    true
                }
                Ok(Outcome::Unchanged) => {
                    card.done.set(vec![Msg::AccountUnchanged]);
                    true
                }
                Ok(Outcome::Stale) => {
                    card.error.set(Some(UiError::Msg(Msg::AccountStale)));
                    true
                }
                Ok(Outcome::Unknown) => {
                    card.error
                        .set(Some(UiError::Msg(Msg::AccountUnknownOutcome)));
                    true
                }
                Ok(Outcome::Refused(msg)) => {
                    card.error.set(Some(UiError::Msg(msg)));
                    false
                }
                Err(err) => {
                    card.error.set(Some(UiError::Server(err.message)));
                    false
                }
            };
            if reread {
                card.password.set(String::new());
                card.read().await;
            }
            // Saving never connects; show what slskd reports now.
            card.net.refresh().await;
            card.busy.set(false);
        });
    }
}

fn form(card: &AccountCard, account: &Account) -> DomNode {
    let ctx = &card.ctx;
    let busy = card.busy.to_computed();
    let submit = bind!(card, || card.submit());
    let blocked = {
        let (view, net, busy) = (card.view.clone(), card.net.view(), card.busy.clone());
        let (username, password) = (card.username.clone(), card.password.clone());
        Computed::from(move |c| {
            busy.get(c)
                || !view.get(c).as_ref().is_some_and(|a| {
                    api::can_save(a, net.get(c).as_ref(), &username.get(c), &password.get(c))
                })
        })
    };
    let busy_engine = card
        .net
        .view()
        .map(|n| !api::engine_idle(n.as_ref()))
        .render_value(bind!(ctx, |shown: bool| if shown {
            dom! { <p id="soulseek-account-disconnect-first" role="status" class="text-xs text-warning">{ctx.prefs.text(Msg::AccountDisconnectFirst)}</p> }
        } else {
            dom! { <span class="hidden" /> }
        }));
    let placeholder = ctx.prefs.text(if account.has_password {
        Msg::AccountPasswordKeepPlaceholder
    } else {
        Msg::AccountPasswordNewPlaceholder
    });
    let password_status = ctx.prefs.text(if account.has_password {
        Msg::AccountPasswordSaved
    } else {
        Msg::AccountNoPassword
    });
    dom! {
        <form id="soulseek-account-form" class="space-y-3" on_submit={submit}>
            <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::AccountIntro)}</p>
            <label class="block space-y-1.5">
                <span class="text-sm font-medium text-white">{ctx.prefs.text(Msg::AccountUsernameLabel)}</span>
                <input id="soulseek-username" type="text" name="soulseek-username" autocomplete="off" spellcheck="false"
                    class={FIELD} value={card.username.clone()}
                    on_input={bind!(card, |v: String| { card.edited(); card.username.set(v); })} disabled={flag(busy.clone())} />
            </label>
            <label class="block space-y-1.5">
                <span class="text-sm font-medium text-white">{ctx.prefs.text(Msg::AccountPasswordLabel)}</span>
                <input id="soulseek-password" type="password" name="soulseek-password" autocomplete="new-password" spellcheck="false"
                    placeholder={placeholder} class={FIELD} value={card.password.clone()}
                    on_input={bind!(card, |v: String| { card.edited(); card.password.set(v); })} disabled={flag(busy)} />
            </label>
            <p id="soulseek-password-status" class="text-xs text-[var(--text-muted)]">{password_status}</p>
            {busy_engine}
            <div class="flex flex-wrap gap-2">
                <button type="submit" id="soulseek-account-save" class={BUTTON} disabled={flag(blocked)}>{ctx.prefs.text(Msg::AccountSave)}</button>
            </div>
        </form>
    }
}

fn locked(card: &AccountCard, account: &Account) -> DomNode {
    let ctx = &card.ctx;
    let msg = account
        .reason
        .as_deref()
        .and_then(api::reason_msg)
        .unwrap_or(Msg::AccountExternal);
    dom! { <p id="soulseek-account-reason" class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(msg)}</p> }
}

pub(super) fn card(card: &AccountCard) -> DomNode {
    let ctx = &card.ctx;
    let body = card
        .view
        .render_value(bind!(ctx, card, |view: Option<Account>| match view {
            Some(account) if account.editable => form(&card, &account),
            Some(account) => locked(&card, &account),
            None => card.read_error.render_value(bind!(ctx, |failed: Option<String>| match failed {
                Some(message) => dom! { <p role="alert" class="text-sm text-danger-light">{message}</p> },
                None => dom! { <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
            })),
        }));
    let done = {
        let (done, locale) = (card.done.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            let locale = locale.get(c);
            let texts: Vec<&str> = done.get(c).iter().map(|m| m.text(locale)).collect();
            (!texts.is_empty()).then(|| texts.join(" "))
        })
    }
    .render_value(|text| match text {
        Some(text) => dom! { <p id="soulseek-account-done" role="status" class="text-sm text-success">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
    dom! {
        <div id="soulseek-account" class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-3">
            <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::NetworkAccountHeading)}</h3>
            {body}{done}{message_view(ctx, card.error.clone())}
        </div>
    }
}
