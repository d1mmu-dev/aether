//! M7 (D-307): the Soulseek network account of the Aether-managed local slskd. Admin only (role
//! admin on the main profile), like the network status and commands (D-306).
//!
//! The account lives in the engine's own configuration file; Aether stores no Soulseek password.
//! Editing is possible only for the deployment-configured managed engine
//! (`AETHER_SLSKD_MANAGED_CONFIG` + `AETHER_SLSKD_MANAGED_ORIGIN`) and only while the stored slskd
//! address is exactly that pinned origin AND the stored API key is one of the managed file's own
//! keys. The same key on any other origin, or another key on this origin, keeps the account
//! read-only: Aether never writes a file on behalf of a different instance.
//!
//! - `GET /soulseek/account`: `{mode, editable, reason, username, hasPassword, generation}` from
//!   the managed file (no network request). Never the password, the path or the key.
//! - `POST /soulseek/account` `{generation, username, password?}`: a blank or absent password
//!   keeps the stored one, and only for the same username. The whole operation holds the slskd
//!   settings lock ([`settings_kv::lock_slskd`]), so the origin, key and generation cannot change
//!   and network commands cannot run meanwhile. Before anything is written: the generation must
//!   match, the file must be safe and bound (debug off, config watch on, `flags.no_connect`
//!   explicitly true), the effective options (admin key) must show `debug` off, the config watch
//!   on, `noConnect` on and the file's username in effect, the options slskd *started* with must
//!   show `debug` off (its log level is fixed at start), and the engine must be fully
//!   disconnected (`Disconnected`, or `None` before its first Connect) with its watchdog off.
//!   These engine checks run before the "nothing to change" answer too, so a busy engine answers
//!   the same for a right or a wrong guess of the stored password. The engine state is read
//!   again immediately before and after the atomic replace; the settings snapshot is re-read
//!   before the replace and before the answer. After the replace the file is committed and the
//!   answer says so: whether the engine showed the new username (`reloadSeen`), whether another
//!   source overrides it, whether it started connecting meanwhile. A password can never be
//!   confirmed by reading (slskd redacts it): a password-only change answers `reloadUnknown`
//!   (the engine may keep the previous password until it reloads; a successful Connect does not
//!   prove the new one). Nothing here connects or disconnects.

use aether_core::config::SlskdManaged;
use aether_db::settings_kv::{self, SlskdConnection};
use aether_library::slskd_config::{
    Account, FileError, Loaded, ManagedFile, Password, PasswordChange, Username,
};
use aether_net::slskd::account::{Idle, OptionsRead};
use aether_net::slskd::{SlskdApiKey, SlskdUrl};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use std::time::Duration;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new().route("/soulseek/account", get(read).post(save))
}

/// A refusal: status, fixed code, fixed English text. Never input or remote text.
pub(super) struct Refusal(StatusCode, &'static str);

impl Refusal {
    pub(super) fn response(self) -> Response {
        let Refusal(status, code) = self;
        (
            status,
            Json(json!({ "error": message(code), "code": code })),
        )
            .into_response()
    }
}

fn message(code: &str) -> &'static str {
    match code {
        "notManaged" => {
            "This server does not manage an slskd instance; edit the account in slskd's own configuration"
        }
        "notConfigured" => "slskd is not turned on with an address",
        "originNotManaged" => {
            "The configured slskd is not the managed local instance; edit its account in its own configuration"
        }
        "keyNotInFile" => "The stored slskd API key does not belong to the managed instance",
        "fileUnavailable" => "The managed slskd configuration cannot be opened",
        "fileUnsafe" => {
            "The managed slskd configuration has unsafe ownership, permissions or links"
        }
        "fileFormat" => {
            "The managed slskd configuration is not in Aether's format; edit it manually"
        }
        "unsupported" => "This system cannot edit the managed configuration safely",
        "debugOn" => "slskd runs in debug mode, which would log the password; turn debug off first",
        "debugAtStartup" => {
            "slskd was started in debug mode, which would log the password; restart it with debug off first"
        }
        "autoConnect" => {
            "slskd would connect by itself at start; set flags.no_connect to true and restart it first"
        }
        "configWatchOff" => {
            "slskd does not watch its configuration file; the change would not apply"
        }
        "overridden" => {
            "Another slskd configuration source overrides the account in the managed file"
        }
        "engineBusy" => "Disconnect from Soulseek first",
        "staleSettings" => "The slskd settings changed; read the account again",
        "conflict" => {
            "The slskd configuration changed meanwhile; nothing was replaced, read it again"
        }
        "foreignBackup" => "The backup name next to the configuration is taken by another file",
        "passwordRequired" => "A new username needs its password",
        "accountRequired" => "Save the Soulseek username and password before connecting",
        "invalidUsername" => {
            "The username must be 1-64 bytes without control characters or surrounding spaces"
        }
        "invalidPassword" => "The password must be 1-256 bytes without control characters",
        "adminKeyRequired" => "slskd refused: its API key needs the administrator role",
        "keyRejected" => "slskd rejected the API key",
        "noAnswer" => "slskd did not answer",
        "outboundOff" => "Outbound connections are turned off",
        "invalidBody" => "The request must be {generation, username, password}",
        _ => "slskd answered unexpectedly",
    }
}

fn file_refusal(e: &FileError) -> Refusal {
    Refusal(
        match e {
            FileError::PasswordRequired => StatusCode::BAD_REQUEST,
            _ => StatusCode::CONFLICT,
        },
        match e {
            FileError::Unsupported => "unsupported",
            FileError::Path | FileError::Io(_) => "fileUnavailable",
            FileError::Unsafe => "fileUnsafe",
            FileError::Format => "fileFormat",
            FileError::DebugOn => "debugOn",
            FileError::ConfigWatchOff => "configWatchOff",
            FileError::AutoConnect => "autoConnect",
            FileError::PasswordRequired => "passwordRequired",
            FileError::ForeignBackup => "foreignBackup",
            FileError::Conflict => "conflict",
        },
    )
}

fn options_refusal(read: &OptionsRead) -> Refusal {
    match read {
        OptionsRead::Options(_) => Refusal(StatusCode::BAD_GATEWAY, "unexpected"),
        OptionsRead::Forbidden => Refusal(StatusCode::BAD_GATEWAY, "adminKeyRequired"),
        OptionsRead::Rejected => Refusal(StatusCode::BAD_GATEWAY, "keyRejected"),
        OptionsRead::NoAnswer => Refusal(StatusCode::GATEWAY_TIMEOUT, "noAnswer"),
        OptionsRead::Unexpected => Refusal(StatusCode::BAD_GATEWAY, "unexpected"),
        OptionsRead::Refused | OptionsRead::Disabled => {
            Refusal(StatusCode::CONFLICT, "outboundOff")
        }
    }
}

/// `Ok` only for an idle engine; a busy one is "disconnect first".
fn require_idle(idle: Idle) -> Result<(), Refusal> {
    Err(match idle {
        Idle::Idle => return Ok(()),
        Idle::Busy => Refusal(StatusCode::CONFLICT, "engineBusy"),
        Idle::Rejected => Refusal(StatusCode::BAD_GATEWAY, "keyRejected"),
        Idle::NoAnswer => Refusal(StatusCode::GATEWAY_TIMEOUT, "noAnswer"),
        Idle::Unexpected => Refusal(StatusCode::BAD_GATEWAY, "unexpected"),
        Idle::Refused | Idle::Disabled => Refusal(StatusCode::CONFLICT, "outboundOff"),
    })
}

/// The managed engine as bound in this snapshot: origin, key, file and its content.
struct Bound {
    url: SlskdUrl,
    key: SlskdApiKey,
    file: ManagedFile,
    loaded: Loaded,
}

/// Why the account is not editable, and whether the snapshot is the managed engine at all.
struct Unbound {
    managed_origin: bool,
    refusal: Refusal,
    /// The file's account, when the binding itself held (e.g. editing refused for `debug`).
    account: Option<Account>,
}

fn bind(managed: Option<&SlskdManaged>, live: &SlskdConnection) -> Result<Bound, Unbound> {
    let external = |code| Unbound {
        managed_origin: false,
        refusal: Refusal(StatusCode::CONFLICT, code),
        account: None,
    };
    let Some(managed) = managed else {
        return Err(external("notManaged"));
    };
    let Some(url) = live
        .url
        .as_deref()
        .filter(|_| live.enabled)
        .and_then(|u| SlskdUrl::parse(u).ok())
    else {
        return Err(external("notConfigured"));
    };
    // Exact canonical origin, no name resolution: the pinned loopback IP literal and port.
    let pinned = SlskdUrl::parse(&managed.origin).ok();
    if pinned.as_ref().map(SlskdUrl::as_str) != Some(url.as_str()) {
        return Err(external("originNotManaged"));
    }
    let local = |refusal, account| Unbound {
        managed_origin: true,
        refusal,
        account,
    };
    let Some(key) = live.api_key.as_deref().and_then(SlskdApiKey::new) else {
        return Err(local(Refusal(StatusCode::CONFLICT, "keyNotInFile"), None));
    };
    let read = ManagedFile::open(&managed.config_file).and_then(|f| Ok((f.read()?, f)));
    let (loaded, file) = match read {
        Ok(read) => read,
        Err(e) => return Err(local(file_refusal(&e), None)),
    };
    if !loaded.holds_api_key(key.expose()) {
        return Err(local(Refusal(StatusCode::CONFLICT, "keyNotInFile"), None));
    }
    if let Err(e) = loaded.safety() {
        return Err(local(file_refusal(&e), Some(loaded.account())));
    }
    Ok(Bound {
        url,
        key,
        file,
        loaded,
    })
}

/// Refuse a managed engine's Connect before any remote command when its account is empty.
/// Already-configured external engines keep their existing connection behavior.
pub(super) fn require_account_for_connect(
    state: &AppState,
    live: &SlskdConnection,
) -> Result<(), Refusal> {
    match bind(state.slskd_managed.as_ref(), live) {
        Ok(bound) => {
            let account = bound.loaded.account();
            if account.username.as_deref().is_none_or(str::is_empty) || !account.has_password {
                return Err(Refusal(StatusCode::CONFLICT, "accountRequired"));
            }
            Ok(())
        }
        Err(unbound) if !unbound.managed_origin => Ok(()),
        Err(unbound) => Err(unbound.refusal),
    }
}

async fn read(State(state): State<AppState>, _admin: AdminUser) -> Result<Json<Value>, ApiError> {
    let mut tx = state.pool.begin().await?;
    settings_kv::lock_slskd(&mut tx).await?;
    let live = settings_kv::slskd_connection_on(&mut tx, &state.cipher).await?;
    tx.commit().await?;
    let (managed, editable, reason, account) = match bind(state.slskd_managed.as_ref(), &live) {
        Ok(bound) => (true, true, None, Some(bound.loaded.account())),
        Err(u) => (u.managed_origin, false, Some(u.refusal.1), u.account),
    };
    Ok(Json(json!({
        "mode": if managed { "managed" } else { "external" },
        "editable": editable,
        "reason": reason,
        "username": account.as_ref().and_then(|a| a.username.clone()),
        "hasPassword": account.is_some_and(|a| a.has_password),
        "generation": live.generation,
    })))
}

/// The request: an object with exactly `generation` (integer), `username` (string) and an
/// optional `password` (string or null). Errors never echo the body.
struct Request {
    generation: i64,
    username: Username,
    password: PasswordChange,
}

fn parse(body: &[u8]) -> Result<Request, Refusal> {
    let invalid = || Refusal(StatusCode::BAD_REQUEST, "invalidBody");
    let value: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let obj = value.as_object().ok_or_else(invalid)?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "generation" | "username" | "password"))
    {
        return Err(invalid());
    }
    let generation = obj
        .get("generation")
        .and_then(Value::as_i64)
        .ok_or_else(invalid)?;
    let username = obj
        .get("username")
        .and_then(Value::as_str)
        .ok_or_else(invalid)?;
    let password = match obj.get("password") {
        None | Some(Value::Null) => None,
        Some(Value::String(p)) if p.is_empty() => None,
        Some(Value::String(p)) => Some(p.as_str()),
        Some(_) => return Err(invalid()),
    };
    let username = Username::parse(username)
        .map_err(|_| Refusal(StatusCode::BAD_REQUEST, "invalidUsername"))?;
    let password = match password {
        None => PasswordChange::Keep,
        Some(p) => PasswordChange::Set(
            Password::parse(p).map_err(|_| Refusal(StatusCode::BAD_REQUEST, "invalidPassword"))?,
        ),
    };
    Ok(Request {
        generation,
        username,
        password,
    })
}

async fn save(
    State(state): State<AppState>,
    _admin: AdminUser,
    body: Bytes,
) -> Result<Response, ApiError> {
    let request = match parse(&body) {
        Ok(r) => r,
        Err(refusal) => return Ok(refusal.response()),
    };
    // One lock for the whole operation: settings saves and network commands wait for it.
    let mut tx = state.pool.begin().await?;
    settings_kv::lock_slskd(&mut tx).await?;
    let live = settings_kv::slskd_connection_on(&mut tx, &state.cipher).await?;
    let outcome = apply(&state, &mut tx, &live, request).await;
    // Nothing in the database changed; the commit only ends the transaction and its lock.
    let _ = tx.commit().await;
    Ok(match outcome {
        Ok(body) => Json(body).into_response(),
        Err(refusal) => refusal.response(),
    })
}

async fn apply(
    state: &AppState,
    tx: &mut sqlx::PgConnection,
    live: &SlskdConnection,
    request: Request,
) -> Result<Value, Refusal> {
    let bound = bind(state.slskd_managed.as_ref(), live).map_err(|u| u.refusal)?;
    if live.generation != request.generation {
        return Err(Refusal(StatusCode::CONFLICT, "staleSettings"));
    }
    let before = bound.loaded.account();
    // `None` = nothing to change; answered only after the engine checks below.
    let content = bound
        .loaded
        .patch(&request.username, &request.password)
        .map_err(|e| file_refusal(&e))?;
    let (url, key) = (&bound.url, Some(&bound.key));

    // The effective options (admin key): debug off, config watch on, and the file's username in
    // effect (otherwise another source overrides the file and the change would be pointless).
    let options = match state.net.slskd_options(url, key).await {
        OptionsRead::Options(o) => o,
        other => return Err(options_refusal(&other)),
    };
    if options.debug {
        return Err(Refusal(StatusCode::CONFLICT, "debugOn"));
    }
    if options.no_config_watch {
        return Err(Refusal(StatusCode::CONFLICT, "configWatchOff"));
    }
    if !options.no_connect {
        return Err(Refusal(StatusCode::CONFLICT, "autoConnect"));
    }
    if options.username != before.username {
        return Err(Refusal(StatusCode::CONFLICT, "overridden"));
    }
    // slskd fixes its log level at start: a debug start keeps logging changed values (the
    // password included) whatever `debug` says now.
    match state.net.slskd_startup_options(url, key).await {
        OptionsRead::Options(o) if o.debug => {
            return Err(Refusal(StatusCode::CONFLICT, "debugAtStartup"));
        }
        OptionsRead::Options(_) => {}
        other => return Err(options_refusal(&other)),
    }
    // Disconnected and no watchdog: a reload then cannot start a connection by itself.
    require_idle(state.net.slskd_idle(url, key).await)?;
    let Some(content) = content else {
        return Ok(json!({ "result": "unchanged" }));
    };

    let prepared = bound
        .file
        .prepare(&bound.loaded, content)
        .map_err(|e| file_refusal(&e))?;
    // Immediately before the replace: the same settings snapshot and still idle.
    let again = settings_kv::slskd_connection_on(tx, &state.cipher).await;
    if !again.is_ok_and(|again| again == *live) {
        return Err(Refusal(StatusCode::CONFLICT, "staleSettings"));
    }
    require_idle(state.net.slskd_idle(url, key).await)?;
    let published = prepared.publish().map_err(|e| file_refusal(&e))?;

    // Committed. Everything below only reports; nothing is undone or retried.
    let busy_after = state.net.slskd_idle(url, key).await != Idle::Idle;
    let (applied, reload_seen) =
        readback(state, url, key, request.username.as_str(), &before).await;
    let settings_changed = !settings_kv::slskd_connection_on(tx, &state.cipher)
        .await
        .is_ok_and(|now| now == *live);
    tracing::info!(
        applied,
        reload_seen,
        durable = published.durable,
        busy_after,
        "managed Soulseek account written"
    );
    Ok(json!({
        "result": "saved",
        "applied": applied,
        "reloadSeen": reload_seen,
        "durable": published.durable,
        "engineBusyAfterSave": busy_after,
        "settingsChanged": settings_changed,
    }))
}

/// Polls the effective options until the engine shows the written username (or the deadline).
/// `passwordUnverified`: the new username is in effect; the password cannot be read back.
/// `overridden`: a username that is neither the old nor the new one is in effect.
/// `savedNotLoaded`: the engine did not show the change in time.
/// `reloadUnknown`: only the password changed. The redacted options look the same before and
/// after a reload (same username, `*****`), so nothing shows whether slskd loaded it.
async fn readback(
    state: &AppState,
    url: &SlskdUrl,
    key: Option<&SlskdApiKey>,
    written: &str,
    before: &Account,
) -> (&'static str, bool) {
    let renamed = before.username.as_deref() != Some(written);
    if !renamed {
        let shown = match state.net.slskd_options(url, key).await {
            OptionsRead::Options(o) => o.username,
            _ => before.username.clone(),
        };
        return if shown.as_deref() == Some(written) {
            ("reloadUnknown", false)
        } else {
            ("overridden", false)
        };
    }
    let deadline = tokio::time::Instant::now() + state.account_readback;
    loop {
        if let OptionsRead::Options(o) = state.net.slskd_options(url, key).await {
            match o.username.as_deref() {
                Some(name) if name == written && o.has_password => {
                    return ("passwordUnverified", true);
                }
                name if name != before.username.as_deref() && name != Some(written) => {
                    return ("overridden", false);
                }
                _ => {}
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return ("savedNotLoaded", false);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
