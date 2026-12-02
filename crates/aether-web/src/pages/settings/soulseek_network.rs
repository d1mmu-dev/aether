//! The normal Soulseek view of the settings section (M7, D-306): the network state slskd reports,
//! explicit Connect/Disconnect, and a plain note on where the downloaded files live. The account
//! form below it is `soulseek_account.rs` (D-307). The engine address and API key are the advanced part (`soulseek.rs`).
//!
//! Nothing connects on its own: state is read every two seconds while this card is mounted,
//! after a command/save, and when the administrator asks. A command is sent once with the settings generation last read; a
//! missing answer is shown as an unknown outcome and the state is read again, never the command.
use super::BUTTON;
use crate::api::soulseek_network::{self as api, Command, Network, Outcome};
use crate::i18n::{self, Msg, UiError};
use crate::ui::{Ctx, flag};
use std::{cell::Cell, rc::Rc};
use vertigo::{
    Computed, DomElement, DomNode, DropResource, Value, bind, dom, get_driver, transaction,
};

const STATUS_POLL_MS: u32 = 2_000;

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
    tested: Value<bool>,
    alive: Rc<Cell<bool>>,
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
            tested: Value::new(false),
            alive: Rc::new(Cell::new(true)),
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
        let result = api::status(&self.ctx.client).await;
        if !self.alive.get() {
            return;
        }
        match result {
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
        if !self.alive.get() || transaction(|c| self.busy.get(c)) {
            return;
        }
        self.done.set(None);
        self.error.set(None);
        self.tested.set(false);
        self.busy.set(true);
        self.read().await;
        self.busy.set(false);
    }

    /// Read-only polling, with at most one status read or command in flight.
    fn poll(&self) {
        if !self.alive.get()
            || transaction(|c| self.busy.get(c) || self.view.get(c).is_some_and(|v| !v.configured))
        {
            return;
        }
        self.busy.set(true);
        let card = self.clone();
        get_driver().spawn(async move {
            card.read().await;
            card.busy.set(false);
        });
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
        if !self.alive.get() {
            return;
        }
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
        self.tested.set(false);
        let card = self.clone();
        get_driver().spawn(async move {
            let outcome = match api::command(&card.ctx.client, which, generation).await {
                Ok(outcome) => Ok(outcome),
                Err(err) => api::failed_command(&err).ok_or(err),
            };
            if !card.alive.get() {
                return;
            }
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
        if !view.configured || !view.reachable || view.problem.is_some() {
            return Some(Msg::NetworkLoginUnavailable.text(locale).to_owned());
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
    let engine = {
        let (view, locale) = (card.view.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            let (msg, tone) = api::engine_state(&view.get(c)?);
            Some((msg.text(locale.get(c)).to_owned(), tone))
        })
    }.render_value(|state| match state {
        Some((text, api::EngineTone::Available)) => dom! { <p id="soulseek-engine-state" role="status" class="text-sm text-success">{text}</p> },
        Some((text, api::EngineTone::NotSetUp)) => dom! { <p id="soulseek-engine-state" role="status" data-tone="neutral" class="text-sm text-[var(--text-secondary)]">{text}</p> },
        Some((text, api::EngineTone::Fault)) => dom! { <p id="soulseek-engine-state" role="status" class="text-sm text-danger-light">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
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
            if card.alive.get() {
                card.tested.set(true);
            }
        }));
    });
    let done = {
        let (done, locale) = (card.done.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| done.get(c).map(|m| m.text(locale.get(c)).to_owned()))
    }
    .render_value(|text| match text {
        Some(text) => dom! { <p role="status" class="text-sm text-success">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
    let test_result = {
        let (tested, view, locale) = (card.tested.clone(), card.view.clone(), ctx.prefs.locale.clone());
        Computed::from(move |c| {
            if !tested.get(c) {
                return None;
            }
            let result = api::engine_test_result(&view.get(c)?);
            let (msg, passed) = match result {
                Ok(msg) => (msg, true),
                Err(msg) => (msg, false),
            };
            Some((msg.text(locale.get(c)).to_owned(), passed))
        })
    }.render_value(|result| match result {
        Some((text, true)) => dom! { <p id="soulseek-network-result" role="status" class="text-sm text-success">{text}</p> },
        Some((text, false)) => dom! { <p role="alert" class="text-sm text-danger-light">{text}</p> },
        None => dom! { <span class="hidden" /> },
    });
    let root = DomElement::new("div")
        .attr_static("id", "soulseek-network")
        .attr_static(
            "class",
            "rounded-lg border border-white/10 bg-white/5 p-4 space-y-3",
        );
    root.append_drop_resource(DropResource::new(bind!(card, || card.alive.set(false))));
    if get_driver().is_browser() {
        root.append_drop_resource(
            get_driver().set_interval(STATUS_POLL_MS, bind!(card, || card.poll())),
        );
    }
    root.child(dom! {
            <div class="flex items-center gap-2">
                <span class={dot} aria-hidden="true"></span>
                <h3 class="text-sm font-semibold text-white">{ctx.prefs.text(Msg::NetworkHeading)}</h3>
            </div>
    }).child(engine)
        .child(dom! { <div class="flex flex-wrap gap-1"><span class="text-sm text-[var(--text-muted)]">{"Soulseek:"}</span>{line}</div> })
        .child(hint(ctx, &card.view, |v| v.retrying && !v.search_ready, Msg::NetworkRetrying))
        .child(hint(ctx, &card.view, |v| v.pending_reconnect, Msg::NetworkPendingReconnect))
        .child(dom! { <div class="flex flex-wrap gap-2">
                <button type="button" id="soulseek-connect" class={BUTTON} on_click={connect} disabled={flag(connect_disabled)}>{ctx.prefs.text(Msg::NetworkConnect)}</button>
                <button type="button" id="soulseek-disconnect" class={BUTTON} on_click={disconnect} disabled={flag(allowed(api::can_disconnect))}>{ctx.prefs.text(Msg::NetworkDisconnect)}</button>
                <button type="button" class={BUTTON} on_click={refresh} disabled={flag(card.busy.to_computed())}>{ctx.prefs.text(Msg::NetworkRefresh)}</button>
            </div> })
        .child(dom! { <p class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NetworkTestHelp)}</p> })
        .child(done)
        .child(super::message_view(ctx, card.error.clone()))
        .child(test_result)
        .child(dom! { <p id="soulseek-mount-note" class="text-xs text-[var(--text-muted)]">{ctx.prefs.text(Msg::NetworkMountNote)}</p> })
        .into()
}
