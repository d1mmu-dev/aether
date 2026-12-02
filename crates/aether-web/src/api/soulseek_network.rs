//! The Soulseek network state of the server's slskd and the explicit Connect/Disconnect commands
//! (M7, D-306). Admin only on the server (role admin on the main profile).
//!
//! The server answers a sanitized state and fixed codes; nothing here sees the slskd address, key
//! or the Soulseek account password. A command carries the settings generation the page last read:
//! when the address or key changed since, the server refuses it (`staleSettings`) and sends nothing.
//! A command is sent once; a missing answer is an unknown outcome and is never re-sent.

use super::client::{ApiClient, ApiError};
use super::codec;
use crate::i18n::Msg;
use serde::Deserialize;
use serde_json::{Value, json};
use vertigo::JsJson;

pub const STATUS_PATH: &str = "/api/soulseek/network";

/// The server's sanitized view. `state` is `None` unless slskd answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Network {
    #[serde(default)]
    pub configured: bool,
    #[serde(default)]
    pub generation: i64,
    #[serde(default)]
    pub reachable: bool,
    #[serde(default)]
    pub problem: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub retrying: bool,
    #[serde(default)]
    pub attempting: bool,
    #[serde(default)]
    pub pending_reconnect: bool,
    #[serde(default)]
    pub search_ready: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Connect,
    Disconnect,
}

impl Command {
    pub fn path(self) -> &'static str {
        match self {
            Command::Connect => "/api/soulseek/network/connect",
            Command::Disconnect => "/api/soulseek/network/disconnect",
        }
    }
}

/// What a command produced, as far as the page can know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Connect started (slskd keeps trying until connected) or disconnected on purpose.
    Accepted,
    /// A running connection attempt was restarted.
    Restarted,
    /// The settings changed since the status was read: nothing was sent.
    Stale,
    /// No answer from slskd (or from the server): it may or may not have been applied.
    Unknown,
    /// Refused with a known reason.
    Refused(Msg),
}

/// The message for a server problem code (status reads and command refusals share them).
pub fn problem_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "keyRejected" => Msg::NetworkKeyRejected,
        "noAnswer" => Msg::NetworkNoAnswer,
        "unexpected" => Msg::NetworkUnexpected,
        "outboundOff" => Msg::NetworkOutboundOff,
        "adminKeyRequired" => Msg::NetworkAdminKeyRequired,
        "notConfigured" => Msg::NetworkNotConfigured,
        "accountRequired" => Msg::AccountSaveFirst,
        _ => return None,
    })
}

/// The label for the state (the logged-in one is built with the account name by the page).
pub fn state_msg(state: &str) -> Option<Msg> {
    Some(match state {
        "disconnected" => Msg::NetworkDisconnected,
        "connecting" => Msg::NetworkConnecting,
        "connected" => Msg::NetworkConnectedNotSignedIn,
        "loggingIn" => Msg::NetworkSigningIn,
        "loggedIn" => Msg::NetworkSignedIn,
        "disconnecting" => Msg::NetworkDisconnecting,
        _ => return None,
    })
}

/// How the passive engine line reads: available (green), not set up yet (neutral: nothing is wrong, the
/// first-run step and a fresh Settings show it) or a fault (red).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineTone {
    Available,
    NotSetUp,
    Fault,
}

pub fn engine_state(n: &Network) -> (Msg, EngineTone) {
    match engine_test_result(n) {
        Ok(msg) => (msg, EngineTone::Available),
        Err(Msg::NetworkNotConfigured) => (Msg::NetworkNotConfigured, EngineTone::NotSetUp),
        Err(msg) => (msg, EngineTone::Fault),
    }
}

/// Check the engine independently of its Soulseek account/login state.
/// No account credentials or network command are required.
pub fn engine_test_result(n: &Network) -> Result<Msg, Msg> {
    if !n.configured {
        return Err(Msg::NetworkNotConfigured);
    }
    if let Some(problem) = n.problem.as_deref() {
        return Err(problem_msg(problem).unwrap_or(Msg::NetworkUnexpected));
    }
    if !n.reachable {
        return Err(Msg::NetworkNoAnswer);
    }
    Ok(Msg::NetworkEngineAvailable)
}

/// Connect is offered while slskd answers and is not signed in (a running attempt is restarted).
pub fn can_connect(n: &Network) -> bool {
    n.configured && n.reachable && n.state.as_deref() != Some("loggedIn")
}

/// Disconnect is offered while slskd answers and is connected, on its way, or retrying.
pub fn can_disconnect(n: &Network) -> bool {
    n.configured
        && n.reachable
        && (n.retrying || !matches!(n.state.as_deref(), None | Some("disconnected")))
}

/// Reads a command answer: success, a coded refusal, or the server's error as received.
pub fn command_outcome(status: u32, body: Value) -> Result<Outcome, ApiError> {
    let text = |name: &str| body.get(name).and_then(Value::as_str).map(str::to_owned);
    if (200..300).contains(&status) {
        return match text("result").as_deref() {
            Some("accepted") => Ok(Outcome::Accepted),
            Some("restarted") => Ok(Outcome::Restarted),
            _ => Err(ApiError {
                status: Some(status),
                message: "unexpected response shape".into(),
            }),
        };
    }
    match text("code").as_deref() {
        Some("staleSettings") => return Ok(Outcome::Stale),
        Some("unknownOutcome") => return Ok(Outcome::Unknown),
        Some(code) => {
            if let Some(msg) = problem_msg(code) {
                return Ok(Outcome::Refused(msg));
            }
        }
        None => {}
    }
    Err(ApiError {
        status: Some(status),
        message: text("error").unwrap_or_else(|| format!("Request failed ({status})")),
    })
}

fn decode_command(status: u32, body: JsJson) -> Result<Outcome, ApiError> {
    let value: Value = codec::decode(body).map_err(|message| ApiError {
        status: Some(status),
        message,
    })?;
    command_outcome(status, value)
}

/// A failed command call: no answer at all (`status` is `None`) is an unknown outcome too.
pub fn failed_command(err: &ApiError) -> Option<Outcome> {
    err.status.is_none().then_some(Outcome::Unknown)
}

pub fn command_body(generation: i64) -> Value {
    json!({ "generation": generation })
}

pub async fn status(client: &ApiClient) -> Result<Network, ApiError> {
    client.get(STATUS_PATH).await
}

/// Sends one command; never repeated here.
pub async fn command(
    client: &ApiClient,
    which: Command,
    generation: i64,
) -> Result<Outcome, ApiError> {
    client
        .post_with(which.path(), &command_body(generation), decode_command)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(v: Value) -> Network {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn status_reads_the_sanitized_fields_only() {
        let n = net(json!({
            "configured": true, "generation": 4, "reachable": true, "problem": null,
            "state": "loggedIn", "username": "me", "retrying": false, "attempting": false,
            "pendingReconnect": true, "searchReady": true
        }));
        assert_eq!(n.generation, 4);
        assert_eq!(n.state.as_deref(), Some("loggedIn"));
        assert_eq!(n.username.as_deref(), Some("me"));
        assert!(n.pending_reconnect && n.search_ready);
        assert_eq!(net(json!({})), Network::default());
    }

    #[test]
    fn connect_and_disconnect_follow_the_reported_state() {
        let mut n = net(json!({"configured": true, "reachable": true, "state": "disconnected"}));
        assert!(can_connect(&n) && !can_disconnect(&n));
        n.retrying = true;
        assert!(
            can_connect(&n) && can_disconnect(&n),
            "a retrying watchdog can be stopped"
        );
        n.state = Some("loggedIn".into());
        assert!(!can_connect(&n) && can_disconnect(&n));
        n.state = Some("connected".into());
        n.retrying = false;
        assert!(
            can_connect(&n) && can_disconnect(&n),
            "connected but not signed in"
        );
        // Unknown state (slskd did not answer) or not configured: no command is offered.
        for n in [
            net(json!({"configured": true, "reachable": false, "problem": "noAnswer"})),
            net(json!({"configured": false})),
        ] {
            assert!(!can_connect(&n) && !can_disconnect(&n), "{n:?}");
        }
    }

    #[test]
    fn engine_check_does_not_require_a_soulseek_account_or_login() {
        for state in [
            "disconnected",
            "connecting",
            "connected",
            "loggingIn",
            "loggedIn",
            "disconnecting",
            "other",
        ] {
            let n = net(
                json!({"configured": true, "reachable": true, "state": state,
                "username": null, "searchReady": false}),
            );
            assert_eq!(engine_test_result(&n), Ok(Msg::NetworkEngineAvailable));
        }
        for (body, message) in [
            (json!({}), Msg::NetworkNotConfigured),
            (json!({"configured": true}), Msg::NetworkNoAnswer),
            (
                json!({"configured": true, "problem": "keyRejected"}),
                Msg::NetworkKeyRejected,
            ),
            (
                json!({"configured": true, "problem": "futureCode"}),
                Msg::NetworkUnexpected,
            ),
        ] {
            assert_eq!(engine_test_result(&net(body)), Err(message));
        }
    }

    #[test]
    fn command_answers_map_to_outcomes() {
        assert_eq!(
            command_outcome(200, json!({"result": "accepted"})).unwrap(),
            Outcome::Accepted
        );
        assert_eq!(
            command_outcome(200, json!({"result": "restarted"})).unwrap(),
            Outcome::Restarted
        );
        assert!(command_outcome(200, json!({})).is_err());
        assert_eq!(
            command_outcome(
                409,
                json!({"code": "staleSettings", "error": "x", "generation": 5})
            )
            .unwrap(),
            Outcome::Stale
        );
        assert_eq!(
            command_outcome(504, json!({"code": "unknownOutcome"})).unwrap(),
            Outcome::Unknown
        );
        for (code, msg) in [
            ("adminKeyRequired", Msg::NetworkAdminKeyRequired),
            ("keyRejected", Msg::NetworkKeyRejected),
            ("unexpected", Msg::NetworkUnexpected),
            ("outboundOff", Msg::NetworkOutboundOff),
            ("notConfigured", Msg::NetworkNotConfigured),
        ] {
            assert_eq!(
                command_outcome(502, json!({"code": code, "error": "e"})).unwrap(),
                Outcome::Refused(msg)
            );
        }
        // Not coded (e.g. the session expired): the error as received, status kept for sign-out.
        let err = command_outcome(401, json!({"error": "Not authenticated"})).unwrap_err();
        assert!(err.is_unauthorized());
        assert_eq!(err.message, "Not authenticated");
        let err = command_outcome(403, json!({"error": "Admin access required"})).unwrap_err();
        assert_eq!(err.status, Some(403));
    }

    #[test]
    fn a_call_without_any_answer_is_an_unknown_outcome() {
        let lost = ApiError {
            status: None,
            message: "network".into(),
        };
        assert_eq!(failed_command(&lost), Some(Outcome::Unknown));
        let answered = ApiError {
            status: Some(500),
            message: "x".into(),
        };
        assert_eq!(failed_command(&answered), None);
    }

    #[test]
    fn every_state_and_problem_has_a_message_and_bodies_carry_only_the_generation() {
        for s in [
            "disconnected",
            "connecting",
            "connected",
            "loggingIn",
            "loggedIn",
            "disconnecting",
        ] {
            assert!(state_msg(s).is_some(), "{s}");
        }
        assert_eq!(state_msg("other"), None);
        for p in ["keyRejected", "noAnswer", "unexpected", "outboundOff"] {
            assert!(problem_msg(p).is_some(), "{p}");
        }
        assert_eq!(command_body(7), json!({"generation": 7}));
        assert_eq!(Command::Connect.path(), "/api/soulseek/network/connect");
        assert_eq!(
            Command::Disconnect.path(),
            "/api/soulseek/network/disconnect"
        );
    }

    #[test]
    fn an_engine_not_set_up_reads_neutral_not_as_a_fault() {
        let off: Network = serde_json::from_value(json!({})).unwrap();
        assert_eq!(
            engine_state(&off),
            (Msg::NetworkNotConfigured, EngineTone::NotSetUp)
        );
        let rejected: Network =
            serde_json::from_value(json!({"configured": true, "problem": "keyRejected"})).unwrap();
        assert_eq!(engine_state(&rejected).1, EngineTone::Fault);
    }
}
