//! The normal Soulseek view of the settings section (M7, D-306): the network state slskd reports,
//! explicit Connect/Disconnect, and a plain note on where the downloaded files live. The account
//! form below it is `soulseek_account.rs` (D-307). The engine address and API key are the advanced part (`soulseek.rs`).
//!
//! Nothing connects on its own: the state is read when the section opens, after a command or a save,
//! and when the administrator asks. A command is sent once with the settings generation last read; a
//! missing answer is shown as an unknown outcome and the state is read again, never the command.
use super::BUTTON;
use crate::api::soulseek_network::{self as api, Command, Network, Outcome};
use crate::i18n::{self, Msg, UiError};
use crate::ui::{Ctx, flag};
use vertigo::{Computed, DomNode, Value, bind, dom, get_driver, transaction};

/// The card's state; clones share it.
#[derive(Clone)]
pub(super) struct NetCard {
    ctx: Ctx,
    /// The last status read; `None` before the first answer or after a failed read.
    view: Value<Option<Network>>,
    read_error: Value<Option<String>>,
    /// One request at a time: a read or a command.
    busy: Value<bool>,
    done: Value<Option<Msg>>,
    account_ready: Value<bool>,
    error: Value<Option<UiError>>,
}

impl NetCard {
    pub(super) fn new(ctx: &Ctx) -> Self {
        let card = NetCard {
            ctx: ctx.clone(),
            view: Value::new(None),
            read_error: Value::new(None),
            busy: Value::new(false),
            done: Value::new(None),
            account_ready: Value::new(false),
            error: Value::new(None),
        };
        if get_driver().is_browser() {
            // Writes are not allowed while rendering: read afterwards.
            get_driver().spawn(bind!(card, async move { card.refresh().await }));
        }
        card
    }

    async fn read(&self) {
        match api::status(&self.ctx.client).await {
            Ok(view) => {
                self.read_error.set(None);
                self.view.set(Some(view));
            }
            Err(err) => {
                self.view.set(None);
                self.read_error.set(Some(err.message));
            }
        }
    }

    /// Reads the state again unless a request is running (then its own re-read follows).
    pub(super) async fn refresh(&self) {
        if transaction(|c| self.busy.get(c)) {
            return;
        }
        self.done.set(None);
        self.error.set(None);
        self.busy.set(true);
        self.read().await;
        self.busy.set(false);
    }

    pub(super) fn account_loaded(&self, account: Option<&crate::api::soulseek_account::Account>) {
        self.account_ready
            .set(account.is_some_and(crate::api::soulseek_account::connection_account_ready));
    }

    /// The last status read, for the account card (it may only be saved while disconnected).
    pub(super) fn view(&self) -> Value<Option<Network>> {
        self.view.clone()
    }

    /// Whether the section has read a status saying slskd is not set up yet.
    pub(super) fn unconfigured(&self) -> Computed<bool> {
        self.view.map(|v| v.as_ref().is_some_and(|v| !v.configured))
    }

    fn send(&self, which: Command) {
        let generation = transaction(|c| {
            if self.busy.get(c) {
                return None;
            }
            self.view.get(c).map(|v| v.generation)
        });
        let Some(generation) = generation else {
            return;
        };
        self.busy.set(true);
        self.done.set(None);
        self.error.set(None);
        let card = self.clone();
        get_driver().spawn(async move {
            let outcome = match api::command(&card.ctx.client, which, generation).await {
                Ok(outcome) => Ok(outcome),
                Err(err) => api::failed_command(&err).ok_or(err),
            };
            match outcome {
                Ok(Outcome::Accepted) => card.done.set(Some(match which {
                    Command::Connect => Msg::NetworkConnectRequested,
                    Command::Disconnect => Msg::NetworkDisconnectRequested,
                })),
                Ok(Outcome::Restarted) => card.done.set(Some(Msg::NetworkRestartRequested)),
                Ok(Outcome::Stale) => card.error.set(Some(UiError::Msg(Msg::NetworkStale))),
                Ok(Outcome::Unknown) => {
                    card.error
                        .set(Some(UiError::Msg(Msg::NetworkUnknownOutcome)));
                }
                Ok(Outcome::Refused(msg)) => card.error.set(Some(UiError::Msg(msg))),
                Err(err) => card.error.set(Some(UiError::Server(err.message))),
            }
            // Whatever happened, show what slskd reports now (one read, not a retry).
            card.read().await;
            card.busy.set(false);
        });
    }
}

/// The state line: localized, with the signed-in account name as slskd reports it.
fn state_line(ctx: &Ctx, view: Value<Option<Network>>) -> Computed<Option<String>> {
    let locale = ctx.prefs.locale.clone();
    Computed::from(move |c| {
        let view = view.get(c)?;
        let locale = locale.get(c);
        if !view.configured {
            return Some(Msg::NetworkNotConfigured.text(locale).to_owned());
        }
        if let Some(problem) = view.problem.as_deref() {
            let msg = api::problem_msg(problem).unwrap_or(Msg::NetworkUnexpected);
            return Some(msg.text(locale).to_owned());
        }
        let state = view.state.as_deref().unwrap_or_default();
        Some(match (state, view.username.as_deref()) {
            ("loggedIn", Some(name)) => i18n::network_signed_in_as(locale, name),
            _ => api::state_msg(state)
                .unwrap_or(Msg::NetworkUnknownState)
                .text(locale)
                .to_owned(),
        })
    })
}

fn hint(ctx: &Ctx, view: &Value<Option<Network>>, on: fn(&Network) -> bool, msg: Msg) -> DomNode {
    view.map(move |v| v.as_ref().is_some_and(on))
        .render_value(bind!(ctx, |shown: bool| if shown {
            dom! { <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(msg)}</p> }
        } else {
            dom! { <span class="hidden" /> }
        }))
}

pub(super) fn card(card: &NetCard) -> DomNode {
    let ctx = &card.ctx;
    let line = state_line(ctx, card.view.clone()).render_value(bind!(ctx, card, |line: Option<String>| {
        match line {
            Some(text) => dom! { <p id="soulseek-network-state" role="status" class="text-sm text-white">{text}</p> },
            None => card.read_error.render_value(bind!(ctx, |failed: Option<String>| match failed {
                Some(message) => dom! { <p role="alert" class="text-sm text-danger-light">{message}</p> },
                None => dom! { <p class="text-sm text-[var(--text-muted)]">{ctx.prefs.text(Msg::Loading)}</p> },
            })),
        }
    }));
    let ready = card
        .view
        .map(|v| v.as_ref().is_some_and(|v| v.search_ready));
    let dot = ready.map(|on| {
        format!(
            "inline-block h-2.5 w-2.5 rounded-full {}",
            if on { "bg-success" } else { "bg-white/30" }
        )
    });
    let allowed = |test: fn(&Network) -> bool| {
        let (view, busy) = (card.view.clone(), card.busy.clone());
        Computed::from(move |c| busy.get(c) || !view.get(c).as_ref().is_some_and(test))
    };
    let network_disabled = allowed(api::can_connect);
    let account_ready = card.account_ready.clone();
    let connect_disabled =
        Computed::from(move |c| network_disabled.get(c) || !account_ready.get(c));
    let connect = bind!(card, |_| card.send(Command::Connect));
    let disconnect = bind!(card, |_| card.send(Command::Disconnect));
    let refresh = bind!(card, |_| {
        get_driver().spawn(bind!(card, async move {
            card.refresh().await;
            if let Some(view) = transaction(|c| card.view.get(c)) {
                match api::connection_test_result(&view) {
                    Ok(msg) => card.done.set(Some(msg)),
                    Err(msg) => card.error.set(Some(UiError::Msg(msg))),
                }
            }
        }));
    });
    let done = {
        let (done, locale) = (card.done.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| done.get(c).map(|m| m.text(locale.get(c)).to_owned()))
    }
    .render_value(|text| match text {
        Some(text) => dom! { <p id="soulseek-network-result" role="status" class="text-sm text-success">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
    dom! {
        <div id="soulseek-network" class="rounded-lg border border-white/10 bg-white/5 p-4 space-y-3">
            <div class="flex items-center gap-2">
                <span class={dot} aria-hidden="true"></span>
                <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::NetworkHeading)}</h3>
            </div>
            {line}
            {hint(ctx, &card.view, |v| v.retrying && !v.search_ready, Msg::NetworkRetrying)}
            {hint(ctx, &card.view, |v| v.pending_reconnect, Msg::NetworkPendingReconnect)}
            <div class="flex flex-wrap gap-2">
                <button type="button" id="soulseek-connect" class={BUTTON} on_click={connect} disabled={flag(connect_disabled)}>{ctx.prefs.text(Msg::NetworkConnect)}</button>
                <button type="button" id="soulseek-disconnect" class={BUTTON} on_click={disconnect} disabled={flag(allowed(api::can_disconnect))}>{ctx.prefs.text(Msg::NetworkDisconnect)}</button>
                <button type="button" class={BUTTON} on_click={refresh} disabled={flag(card.busy.to_computed())}>{ctx.prefs.text(Msg::NetworkRefresh)}</button>
            </div>
            <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NetworkTestHelp)}</p>
            {done}{super::message_view(ctx, card.error.clone())}
            <p id="soulseek-mount-note" class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NetworkMountNote)}</p>
        </div>
    }
}
