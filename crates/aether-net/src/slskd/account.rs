//! The reads behind the managed Soulseek account save (M7, D-307), verified against slskd 0.26.2
//! (tree e472ecd7):
//!
//! - `GET /api/v0/options` (`OptionsController.Current`, Administrator role, any auth policy so an
//!   API key works) answers the effective options after every configuration source, redacted:
//!   `[Secret]` strings such as `soulseek.password` read `"*****"`, null stays null. Only `debug`,
//!   `flags.noConfigWatch`, `soulseek.username` and whether a password is set are kept. The
//!   password itself is never available, so a password-only change cannot be confirmed here.
//!   `flags.noConnect` is kept too.
//! - `GET /api/v0/options/startup` (`OptionsController.Startup`, same authorization) answers the
//!   options the process started with (`OptionsAtStartup.Redact()`, the same `Options` shape).
//!   slskd sets its log level once from the startup `debug` (`Program.ConfigureGlobalLogger`);
//!   a later `debug: false` in the file does not lower it, and `Application.OptionsMonitor_OnChange`
//!   logs every changed option value at debug level. Only its `debug` is used.
//! - `GET /api/v0/application` (`ApplicationController.State`, any role) is read strictly for the
//!   save's precondition: every `server` flag and both watchdog flags must be present booleans and
//!   all false, and the state string exactly `Disconnected` or `None` (the empty
//!   `SoulseekClientStates` set, what slskd reports before its first Connect). Anything missing or
//!   unknown is [`Idle::Unexpected`], never idle.
//!
//! One request each, no redirects, no proxy, bounded bodies; results carry no URL, header or body.

use std::time::Duration;

use reqwest::StatusCode;
use reqwest::header::ACCEPT;
use serde_json::Value;

use super::{BodyError, SlskdApiKey, SlskdUrl, client, key_header, read_capped, with_key};

/// The largest `/options` answer read (the whole option tree, redacted).
const MAX_OPTIONS_BODY: usize = 512 * 1024;
/// The largest `/application` answer read.
const MAX_STATE_BODY: usize = 256 * 1024;

/// The effective engine options the save depends on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineOptions {
    /// slskd logs changed option values (the password included) at debug level.
    pub debug: bool,
    /// slskd does not reload its configuration file.
    pub no_config_watch: bool,
    /// slskd does not connect by itself when it starts.
    pub no_connect: bool,
    /// The effective Soulseek username (after file, environment and command line).
    pub username: Option<String>,
    /// A Soulseek password is configured (its value is redacted by slskd).
    pub has_password: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionsRead {
    Options(EngineOptions),
    /// 403: the key lacks the Administrator role.
    Forbidden,
    /// 401: the key was refused.
    Rejected,
    /// No answer: refused connection, DNS/TLS failure or timeout.
    NoAnswer,
    /// Another status, a redirect, an oversized, undecodable or incomplete answer.
    Unexpected,
    /// Not sent: the network guard refuses the host.
    Refused,
    /// Not sent: the process has no outbound client.
    Disabled,
}

/// Whether the engine is idle enough for an account change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Idle {
    /// Disconnected, nothing in progress, the connection watchdog off.
    Idle,
    /// Connected, on its way in or out, or the watchdog is on (it would reconnect with the new
    /// account as soon as the configuration changes).
    Busy,
    /// 401/403.
    Rejected,
    NoAnswer,
    Unexpected,
    Refused,
    Disabled,
}

fn endpoint(url: &SlskdUrl, path: &str) -> reqwest::Url {
    let mut target = url.0.clone();
    target.set_path(path);
    target
}

/// Why a GET did not produce a body.
enum Failed {
    Status(StatusCode),
    NoAnswer,
    Unexpected,
    Refused,
}

async fn get_json(
    url: &SlskdUrl,
    path: &str,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
    cap: usize,
) -> Result<Value, Failed> {
    let target = endpoint(url, path);
    if crate::guard::refuses(&target, deny_real) {
        return Err(Failed::Refused);
    }
    let http = client(timeout).ok_or(Failed::NoAnswer)?;
    let key = key_header(key).map_err(|_| Failed::Unexpected)?;
    let res = with_key(http.get(target).header(ACCEPT, "application/json"), &key)
        .send()
        .await
        .map_err(|_| Failed::NoAnswer)?;
    if !res.status().is_success() {
        return Err(Failed::Status(res.status()));
    }
    let body = read_capped(res, cap).await.map_err(|e| match e {
        BodyError::Timeout => Failed::NoAnswer,
        _ => Failed::Unexpected,
    })?;
    serde_json::from_slice(&body).map_err(|_| Failed::Unexpected)
}

fn bool_at(v: &Value, pointer: &str) -> Option<bool> {
    v.pointer(pointer).and_then(Value::as_bool)
}

/// An optional credential string; slskd omits null properties on a pristine instance.
/// Non-string values remain invalid.
fn text_at<'a>(v: &'a Value, pointer: &str) -> Result<Option<&'a str>, ()> {
    match v.pointer(pointer) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s)),
        _ => Err(()),
    }
}

fn decode_options(v: &Value) -> Option<EngineOptions> {
    // Only the optional credential fields may be absent, not the account section itself.
    v.get("soulseek")?.as_object()?;
    let username = text_at(v, "/soulseek/username").ok()?;
    if let Some(name) = username
        && (name.len() > super::network::MAX_USERNAME_BYTES || name.chars().any(char::is_control))
    {
        return None;
    }
    let password = text_at(v, "/soulseek/password").ok()?;
    Some(EngineOptions {
        debug: bool_at(v, "/debug")?,
        no_config_watch: bool_at(v, "/flags/noConfigWatch")?,
        no_connect: bool_at(v, "/flags/noConnect")?,
        username: username.map(str::to_owned),
        has_password: password.is_some_and(|p| !p.is_empty()),
    })
}

/// Reads the effective (redacted) options once.
pub async fn read_options(
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
) -> OptionsRead {
    options_at(url, "/api/v0/options", key, deny_real, timeout).await
}

/// Reads the (redacted) options the engine started with once.
pub async fn read_startup_options(
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
) -> OptionsRead {
    options_at(url, "/api/v0/options/startup", key, deny_real, timeout).await
}

async fn options_at(
    url: &SlskdUrl,
    path: &str,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
) -> OptionsRead {
    match get_json(url, path, key, deny_real, timeout, MAX_OPTIONS_BODY).await {
        Ok(v) => decode_options(&v).map_or(OptionsRead::Unexpected, OptionsRead::Options),
        Err(Failed::Status(StatusCode::FORBIDDEN)) => OptionsRead::Forbidden,
        Err(Failed::Status(StatusCode::UNAUTHORIZED)) => OptionsRead::Rejected,
        Err(Failed::Status(_) | Failed::Unexpected) => OptionsRead::Unexpected,
        Err(Failed::NoAnswer) => OptionsRead::NoAnswer,
        Err(Failed::Refused) => OptionsRead::Refused,
    }
}

const KNOWN_STATES: [&str; 6] = [
    "Disconnected",
    "Connecting",
    "Connected",
    "LoggingIn",
    "LoggedIn",
    "Disconnecting",
];

fn decode_idle(v: &Value) -> Option<Idle> {
    let state = v.pointer("/server/state").and_then(Value::as_str)?;
    let mut busy = false;
    for pointer in [
        "/server/isConnected",
        "/server/isConnecting",
        "/server/isLoggedIn",
        "/server/isLoggingIn",
        "/connectionWatchdog/isEnabled",
        "/connectionWatchdog/isAttemptingConnection",
    ] {
        busy |= bool_at(v, pointer)?;
    }
    // Optional in the contract; when present it must be a boolean.
    match v.pointer("/server/isTransitioning") {
        None => {}
        Some(Value::Bool(b)) => busy |= *b,
        Some(_) => return None,
    }
    // `None` is the empty flag set (never connected since start): only ever alone.
    if state == "None" {
        return Some(if busy { Idle::Busy } else { Idle::Idle });
    }
    let parts: Vec<&str> = state.split(',').map(str::trim).collect();
    if parts.iter().any(|p| !KNOWN_STATES.contains(p)) {
        return None;
    }
    busy |= parts.iter().any(|p| *p != "Disconnected");
    Some(if busy { Idle::Busy } else { Idle::Idle })
}

/// Reads the network state once, strictly.
pub async fn read_idle(
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    deny_real: bool,
    timeout: Duration,
) -> Idle {
    match get_json(
        url,
        "/api/v0/application",
        key,
        deny_real,
        timeout,
        MAX_STATE_BODY,
    )
    .await
    {
        Ok(v) => decode_idle(&v).unwrap_or(Idle::Unexpected),
        Err(Failed::Status(StatusCode::FORBIDDEN | StatusCode::UNAUTHORIZED)) => Idle::Rejected,
        Err(Failed::Status(_) | Failed::Unexpected) => Idle::Unexpected,
        Err(Failed::NoAnswer) => Idle::NoAnswer,
        Err(Failed::Refused) => Idle::Refused,
    }
}

impl crate::Net {
    /// [`read_options`] under this process's network guard; a disabled client sends nothing.
    pub async fn slskd_options(&self, url: &SlskdUrl, key: Option<&SlskdApiKey>) -> OptionsRead {
        let Some(live) = &self.live else {
            return OptionsRead::Disabled;
        };
        read_options(url, key, live.cfg.deny_real, super::CHECK_TIMEOUT).await
    }

    /// [`read_startup_options`] under this process's network guard; a disabled client sends nothing.
    pub async fn slskd_startup_options(
        &self,
        url: &SlskdUrl,
        key: Option<&SlskdApiKey>,
    ) -> OptionsRead {
        let Some(live) = &self.live else {
            return OptionsRead::Disabled;
        };
        read_startup_options(url, key, live.cfg.deny_real, super::CHECK_TIMEOUT).await
    }

    /// [`read_idle`] under this process's network guard; a disabled client sends nothing.
    pub async fn slskd_idle(&self, url: &SlskdUrl, key: Option<&SlskdApiKey>) -> Idle {
        let Some(live) = &self.live else {
            return Idle::Disabled;
        };
        read_idle(url, key, live.cfg.deny_real, super::CHECK_TIMEOUT).await
    }
}
