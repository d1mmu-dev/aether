//! The Soulseek network state of an slskd instance and the explicit connect/disconnect commands
//! (M7, D-306), verified against the slskd 0.26.2 sources (tree e472ecd7):
//!
//! - `GET /api/v0/application` (`ApplicationController.State`, any key role) answers the whole
//!   application state; only `server` flags, `user.username`, `connectionWatchdog` and
//!   `pendingReconnect` are read, everything else is dropped unread.
//! - `PUT /api/v0/server` (`ServerController.Connect`) starts the connection watchdog (200) or
//!   restarts a running one (205). The watchdog then keeps retrying with backoff until connected
//!   or disconnected; that is slskd's behaviour, not a retry here.
//! - `DELETE /api/v0/server` (`ServerController.Disconnect`, `[FromBody] string message`) stops
//!   the watchdog and disconnects on purpose (204).
//! - The server controller is `[Authorize(Roles = Administrator)]` on the class, so a readonly or
//!   readwrite key gets 403 there ([`CommandOutcome::Forbidden`]).
//!
//! The Soulseek account itself lives in the instance's configuration (file, environment or
//! command line); slskd 0.26.2 offers no API-key route that sets it, so nothing here sends or
//! reads Soulseek credentials. Every call is one request: a command whose answer is lost is
//! [`CommandOutcome::Unknown`] and is never sent again.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::Deserialize;

use super::{BodyError, SlskdApiKey, SlskdUrl, client, key_header, read_capped, with_key};

/// The longest account name kept from an answer, in UTF-8 bytes; a longer, blank or
/// control-carrying name is left out, never truncated.
pub const MAX_USERNAME_BYTES: usize = 255;
/// The largest `/application` answer read (it also lists rooms, users and share counts).
const MAX_STATE_BODY: usize = 256 * 1024;
/// The message slskd logs for an intentional disconnect.
const DISCONNECT_MESSAGE: &str = "Disconnected from Aether";

/// Where the instance stands on the Soulseek network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkState {
    Disconnected,
    Connecting,
    /// Connected to the server, not (yet) logged in.
    Connected,
    LoggingIn,
    /// Connected and logged in: searches and downloads can work.
    LoggedIn,
    Disconnecting,
}

/// A sanitized view of the instance's state: no address, endpoint, key or other remote text but
/// the bounded account name of a logged-in session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkStatus {
    pub state: NetworkState,
    /// The logged-in account; `None` unless [`NetworkState::LoggedIn`].
    pub username: Option<String>,
    /// slskd's connection watchdog is on: it keeps (re)trying until connected or disconnected.
    pub retrying: bool,
    /// An attempt is running or waiting for its next try.
    pub attempting: bool,
    /// A changed setting needs a disconnect and reconnect to take effect.
    pub pending_reconnect: bool,
}

/// What reading the state found. Carries no URL, header or body text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusRead {
    Status(NetworkStatus),
    /// 401/403: the key was refused.
    Rejected,
    /// No answer: refused connection, DNS/TLS failure or timeout.
    NoAnswer,
    /// Another status, a redirect, an oversized or undecodable answer.
    Unexpected,
    /// Not sent: the network guard refuses the host.
    Refused,
    /// Not sent: the process has no outbound client.
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Connect,
    Disconnect,
}

/// What a command produced. Carries no URL, header or body text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandOutcome {
    /// 200 (connect started) or 204 (disconnected).
    Accepted,
    /// 205: a running connection attempt was restarted.
    Restarted,
    /// 403: the key lacks the Administrator role (or the instance is a relay agent).
    Forbidden,
    /// 401: the key was refused.
    Rejected,
    /// No answer: the command may or may not have been applied.
    Unknown,
    /// Any other answer, redirects included (never followed).
    Unexpected,
    /// Not sent: the network guard refuses the host.
    Refused,
    /// Not sent: the process has no outbound client.
    Disabled,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireState {
    #[serde(default)]
    pending_reconnect: bool,
    #[serde(default)]
    server: Option<WireServer>,
    #[serde(default)]
    connection_watchdog: Option<WireWatchdog>,
    #[serde(default)]
    user: Option<WireUser>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireServer {
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    is_connected: bool,
    #[serde(default)]
    is_connecting: bool,
    #[serde(default)]
    is_logged_in: bool,
    #[serde(default)]
    is_logging_in: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireWatchdog {
    #[serde(default)]
    is_enabled: bool,
    #[serde(default)]
    is_attempting_connection: bool,
}

#[derive(Deserialize)]
struct WireUser {
    #[serde(default)]
    username: Option<String>,
}

fn usable_name(name: &str) -> bool {
    name.len() <= MAX_USERNAME_BYTES
        && !name.trim().is_empty()
        && !name.chars().any(char::is_control)
}

impl WireState {
    fn into_status(self) -> NetworkStatus {
        let server = self.server;
        let flag = |f: &str| {
            server
                .as_ref()
                .and_then(|s| s.state.as_deref())
                .is_some_and(|s| s.split(',').any(|x| x.trim() == f))
        };
        let state = match &server {
            Some(s) if s.is_connected && s.is_logged_in => NetworkState::LoggedIn,
            Some(s) if s.is_logging_in => NetworkState::LoggingIn,
            Some(s) if s.is_connecting => NetworkState::Connecting,
            _ if flag("Disconnecting") => NetworkState::Disconnecting,
            Some(s) if s.is_connected => NetworkState::Connected,
            _ => NetworkState::Disconnected,
        };
        let username = (state == NetworkState::LoggedIn)
            .then(|| self.user.and_then(|u| u.username))
            .flatten()
            .filter(|u| usable_name(u));
        let watchdog = self.connection_watchdog;
        NetworkStatus {
            state,
            username,
            retrying: watchdog.as_ref().is_some_and(|w| w.is_enabled),
            attempting: watchdog
                .as_ref()
                .is_some_and(|w| w.is_attempting_connection),
            pending_reconnect: self.pending_reconnect,
        }
    }
}

fn endpoint(url: &SlskdUrl, path: &str) -> reqwest::Url {
    let mut target = url.0.clone();
    target.set_path(path);
    target
}

/// Reads the instance's network state once.
pub async fn read_status(
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
) -> StatusRead {
    let target = endpoint(url, "/api/v0/application");
    if crate::guard::refuses(&target, deny_real) {
        return StatusRead::Refused;
    }
    let Some(http) = client(timeout) else {
        return StatusRead::NoAnswer;
    };
    let Ok(key) = key_header(key) else {
        return StatusRead::Unexpected;
    };
    let rb = with_key(http.get(target).header(ACCEPT, "application/json"), &key);
    let Ok(res) = rb.send().await else {
        return StatusRead::NoAnswer;
    };
    let status = res.status();
    if status == StatusCode::UNAUTHORIZED || status == StatusCode::FORBIDDEN {
        return StatusRead::Rejected;
    }
    if !status.is_success() {
        return StatusRead::Unexpected;
    }
    let body = match read_capped(res, MAX_STATE_BODY).await {
        Ok(body) => body,
        Err(BodyError::Timeout) => return StatusRead::NoAnswer,
        Err(_) => return StatusRead::Unexpected,
    };
    match serde_json::from_slice::<WireState>(&body) {
        Ok(wire) => StatusRead::Status(wire.into_status()),
        Err(_) => StatusRead::Unexpected,
    }
}

/// Sends one connect (`PUT`) or disconnect (`DELETE`) to the instance's server resource. Never
/// repeated, never followed through a redirect.
pub async fn send_command(
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    command: Command,
    deny_real: bool,
    timeout: Duration,
) -> CommandOutcome {
    let target = endpoint(url, "/api/v0/server");
    if crate::guard::refuses(&target, deny_real) {
        return CommandOutcome::Refused;
    }
    // Nothing was sent without a client.
    let Some(http) = client(timeout) else {
        return CommandOutcome::Unexpected;
    };
    let Ok(key) = key_header(key) else {
        return CommandOutcome::Unexpected;
    };
    let rb = match command {
        Command::Connect => http.put(target),
        Command::Disconnect => http
            .delete(target)
            .header(CONTENT_TYPE, "application/json")
            .body(serde_json::Value::from(DISCONNECT_MESSAGE).to_string()),
    };
    let Ok(res) = with_key(rb, &key).send().await else {
        return CommandOutcome::Unknown;
    };
    match res.status() {
        StatusCode::OK | StatusCode::NO_CONTENT => CommandOutcome::Accepted,
        StatusCode::RESET_CONTENT => CommandOutcome::Restarted,
        StatusCode::UNAUTHORIZED => CommandOutcome::Rejected,
        StatusCode::FORBIDDEN => CommandOutcome::Forbidden,
        _ => CommandOutcome::Unexpected,
    }
}

impl crate::Net {
    /// [`read_status`] under this process's network guard; a disabled client sends nothing.
    pub async fn slskd_network_status(
        &self,
        url: &SlskdUrl,
        key: Option<&SlskdApiKey>,
    ) -> StatusRead {
        let Some(live) = &self.live else {
            return StatusRead::Disabled;
        };
        read_status(url, key, live.cfg.deny_real, super::CHECK_TIMEOUT).await
    }

    /// [`send_command`] under this process's network guard; a disabled client sends nothing.
    pub async fn slskd_command(
        &self,
        url: &SlskdUrl,
        key: Option<&SlskdApiKey>,
        command: Command,
    ) -> CommandOutcome {
        let Some(live) = &self.live else {
            return CommandOutcome::Disabled;
        };
        send_command(url, key, command, live.cfg.deny_real, super::CHECK_TIMEOUT).await
    }
}
