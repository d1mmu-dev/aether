//! The Soulseek network account of the server's managed local slskd (M7, D-307). Admin only on the
//! server (role admin on the main profile).
//!
//! The server answers whether the account is editable here, and why not; the username and whether
//! a password is saved. Never the password. A save carries the settings generation last read, the
//! username and, only when typed, a new password (a blank password keeps the saved one for the same
//! username). Saving writes slskd's configuration and never connects; the password is checked at
//! the next explicit Connect. A password-only change can never be seen in effect (slskd redacts
//! it): it is shown as saved in the file, with the previous password possibly still in use. A save
//! is sent once; a missing answer is an unknown outcome.

use super::client::{ApiClient, ApiError};
use super::codec;
use super::soulseek_network::Network;
use crate::i18n::Msg;
use serde::Deserialize;
use serde_json::{Map, Value};
use vertigo::JsJson;

pub const PATH: &str = "/api/soulseek/account";

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    /// `managed` (the local engine Aether manages) or `external`.
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub editable: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub generation: i64,
}

/// How far a written account is known to be in effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// slskd shows the username; the password is only checked by Connect.
    PasswordUnverified { reload_seen: bool },
    /// slskd did not show the change in time.
    NotLoaded,
    /// Another slskd setting overrides the username.
    Overridden,
    /// Only the password changed: slskd cannot show whether it reloaded the file.
    ReloadUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The file was written (it is not undone, whatever follows).
    Saved {
        applied: Applied,
        durable: bool,
        busy_after: bool,
    },
    Unchanged,
    /// The settings changed since the account was read: nothing was written.
    Stale,
    /// No answer: the account may or may not have been written.
    Unknown,
    Refused(Msg),
}

/// The message for a reason the account is not editable, or a refused save.
pub fn reason_msg(code: &str) -> Option<Msg> {
    Some(match code {
        "notManaged" | "originNotManaged" => Msg::AccountExternal,
        "notConfigured" => Msg::NetworkNotConfigured,
        "keyNotInFile" => Msg::AccountKeyNotInFile,
        "fileUnavailable" => Msg::AccountFileUnavailable,
        "fileUnsafe" => Msg::AccountFileUnsafe,
        "fileFormat" => Msg::AccountFileFormat,
        "unsupported" => Msg::AccountUnsupported,
        "debugOn" => Msg::AccountDebugOn,
        "debugAtStartup" => Msg::AccountDebugAtStartup,
        "autoConnect" => Msg::AccountAutoConnect,
        "configWatchOff" => Msg::AccountConfigWatchOff,
        "overridden" => Msg::AccountOverriddenRefused,
        "engineBusy" => Msg::AccountDisconnectFirst,
        "conflict" => Msg::AccountConflict,
        "foreignBackup" => Msg::AccountForeignBackup,
        "passwordRequired" => Msg::AccountPasswordRequired,
        "invalidUsername" => Msg::AccountInvalidUsername,
        "invalidPassword" => Msg::AccountInvalidPassword,
        "adminKeyRequired" => Msg::AccountAdminKeyRequired,
        "keyRejected" => Msg::NetworkKeyRejected,
        "noAnswer" => Msg::NetworkNoAnswer,
        "unexpected" => Msg::NetworkUnexpected,
        "outboundOff" => Msg::NetworkOutboundOff,
        _ => return None,
    })
}

/// The managed client needs a saved account before Connect; external accounts live in slskd.
pub fn connection_account_ready(account: &Account) -> bool {
    match account.mode.as_str() {
        "managed" => {
            account.has_password && account.username.as_deref().is_some_and(|s| !s.is_empty())
        }
        "external" => true,
        _ => false,
    }
}

/// slskd must be fully disconnected, with nothing retrying, before its account changes.
pub fn engine_idle(n: Option<&Network>) -> bool {
    n.is_some_and(|n| {
        n.configured
            && n.reachable
            && n.state.as_deref() == Some("disconnected")
            && !n.retrying
            && !n.attempting
    })
}

/// Whether the typed form can be sent: an editable account, an idle engine, a username, and a
/// password unless the saved one is kept for the same username.
pub fn can_save(
    account: &Account,
    network: Option<&Network>,
    username: &str,
    password: &str,
) -> bool {
    let keeps = password.is_empty()
        && account.has_password
        && account.username.as_deref() == Some(username);
    account.editable
        && engine_idle(network)
        && !username.is_empty()
        && (!password.is_empty() || keeps)
}

/// `{generation, username[, password]}`: a blank password is left out (kept by the server).
pub fn save_body(generation: i64, username: &str, password: &str) -> Value {
    let mut body = Map::new();
    body.insert("generation".into(), generation.into());
    body.insert("username".into(), username.into());
    if !password.is_empty() {
        body.insert("password".into(), password.into());
    }
    Value::Object(body)
}

/// Reads a save answer: success, a coded refusal, or the server's error as received.
pub fn save_outcome(status: u32, body: Value) -> Result<Outcome, ApiError> {
    let text = |name: &str| body.get(name).and_then(Value::as_str).map(str::to_owned);
    let flag = |name: &str| body.get(name).and_then(Value::as_bool);
    let shape = || ApiError {
        status: Some(status),
        message: "unexpected response shape".into(),
    };
    if (200..300).contains(&status) {
        return match text("result").as_deref() {
            Some("unchanged") => Ok(Outcome::Unchanged),
            Some("saved") => {
                let applied = match text("applied").as_deref() {
                    Some("passwordUnverified") => Applied::PasswordUnverified {
                        reload_seen: flag("reloadSeen").unwrap_or(false),
                    },
                    Some("savedNotLoaded") => Applied::NotLoaded,
                    Some("overridden") => Applied::Overridden,
                    Some("reloadUnknown") => Applied::ReloadUnknown,
                    _ => return Err(shape()),
                };
                Ok(Outcome::Saved {
                    applied,
                    // Unknown is reported as the less reassuring value.
                    durable: flag("durable").unwrap_or(false),
                    busy_after: flag("engineBusyAfterSave").unwrap_or(true),
                })
            }
            _ => Err(shape()),
        };
    }
    match text("code").as_deref() {
        Some("staleSettings") => return Ok(Outcome::Stale),
        Some(code) => {
            if let Some(msg) = reason_msg(code) {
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

/// The messages for a written account: what is known, and the warnings that apply.
pub fn saved_msgs(applied: Applied, durable: bool, busy_after: bool) -> Vec<Msg> {
    let mut msgs = vec![match applied {
        Applied::PasswordUnverified { reload_seen: true } => Msg::AccountSavedUsernameShown,
        // Never read as "the new password is in effect".
        Applied::PasswordUnverified { reload_seen: false } | Applied::ReloadUnknown => {
            Msg::AccountSavedReloadUnknown
        }
        Applied::NotLoaded => Msg::AccountSavedNotLoaded,
        Applied::Overridden => Msg::AccountSavedOverridden,
    }];
    if !durable {
        msgs.push(Msg::AccountNotDurable);
    }
    if busy_after {
        msgs.push(Msg::AccountBusyAfterSave);
    }
    msgs
}

fn decode_save(status: u32, body: JsJson) -> Result<Outcome, ApiError> {
    let value: Value = codec::decode(body).map_err(|message| ApiError {
        status: Some(status),
        message,
    })?;
    save_outcome(status, value)
}

/// A failed save call: no answer at all (`status` is `None`) is an unknown outcome.
pub fn failed_save(err: &ApiError) -> Option<Outcome> {
    err.status.is_none().then_some(Outcome::Unknown)
}

pub async fn load(client: &ApiClient) -> Result<Account, ApiError> {
    client.get(PATH).await
}

/// Sends one save; never repeated here.
pub async fn save(
    client: &ApiClient,
    generation: i64,
    username: &str,
    password: &str,
) -> Result<Outcome, ApiError> {
    client
        .post_with(
            PATH,
            &save_body(generation, username, password),
            decode_save,
        )
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn connecting_requires_a_saved_managed_account() {
        let mut a = Account {
            mode: "managed".into(),
            ..Default::default()
        };
        assert!(!connection_account_ready(&a));
        a.username = Some("listener".into());
        assert!(!connection_account_ready(&a));
        a.has_password = true;
        assert!(connection_account_ready(&a));
        a.username = Some(String::new());
        assert!(!connection_account_ready(&a));
        a.mode = "external".into();
        assert!(connection_account_ready(&a));
        a.mode.clear();
        assert!(!connection_account_ready(&a));
        assert_eq!(
            super::super::soulseek_network::problem_msg("accountRequired"),
            Some(Msg::AccountSaveFirst)
        );
    }

    fn account(v: Value) -> Account {
        serde_json::from_value(v).unwrap()
    }

    fn net(v: Value) -> Network {
        serde_json::from_value(v).unwrap()
    }

    fn idle() -> Network {
        net(json!({"configured": true, "reachable": true, "state": "disconnected"}))
    }

    #[test]
    fn the_account_reads_only_its_fields() {
        let a = account(json!({
            "mode": "managed", "editable": true, "reason": null, "username": "me",
            "hasPassword": true, "generation": 3
        }));
        assert_eq!(a.mode, "managed");
        assert!(a.editable && a.has_password);
        assert_eq!(a.username.as_deref(), Some("me"));
        assert_eq!(a.generation, 3);
        assert_eq!(account(json!({})), Account::default());
    }

    #[test]
    fn saving_needs_an_editable_account_and_a_disconnected_engine() {
        let a = account(json!({"editable": true, "username": "me", "hasPassword": true}));
        assert!(can_save(&a, Some(&idle()), "me", "new-pass"));
        assert!(
            can_save(&a, Some(&idle()), "me", ""),
            "same username keeps the password"
        );
        assert!(
            !can_save(&a, Some(&idle()), "other", ""),
            "a new username needs its password"
        );
        assert!(can_save(&a, Some(&idle()), "other", "pw"));
        assert!(!can_save(&a, Some(&idle()), "", "pw"));
        let locked = account(json!({"editable": false, "reason": "notManaged"}));
        assert!(!can_save(&locked, Some(&idle()), "me", "pw"));
        let fresh = account(json!({"editable": true}));
        assert!(
            !can_save(&fresh, Some(&idle()), "me", ""),
            "nothing saved to keep"
        );
        // Connected, on its way, retrying, unknown or unreadable: Disconnect first.
        for n in [
            net(json!({"configured": true, "reachable": true, "state": "loggedIn"})),
            net(json!({"configured": true, "reachable": true, "state": "connecting"})),
            net(
                json!({"configured": true, "reachable": true, "state": "disconnected", "retrying": true}),
            ),
            net(
                json!({"configured": true, "reachable": true, "state": "disconnected", "attempting": true}),
            ),
            net(json!({"configured": true, "reachable": false, "problem": "noAnswer"})),
        ] {
            assert!(!can_save(&a, Some(&n), "me", "pw"), "{n:?}");
        }
        assert!(!can_save(&a, None, "me", "pw"));
    }

    #[test]
    fn a_blank_password_is_left_out_of_the_body() {
        assert_eq!(
            save_body(4, "me", ""),
            json!({"generation": 4, "username": "me"})
        );
        assert_eq!(
            save_body(4, "me", " p w "),
            json!({"generation": 4, "username": "me", "password": " p w "})
        );
    }

    #[test]
    fn save_answers_map_to_outcomes() {
        assert_eq!(
            save_outcome(200, json!({"result": "unchanged"})).unwrap(),
            Outcome::Unchanged
        );
        assert_eq!(
            save_outcome(
                200,
                json!({"result": "saved", "applied": "passwordUnverified",
                "reloadSeen": true, "durable": true, "engineBusyAfterSave": false})
            )
            .unwrap(),
            Outcome::Saved {
                applied: Applied::PasswordUnverified { reload_seen: true },
                durable: true,
                busy_after: false
            }
        );
        for (applied, want) in [
            ("savedNotLoaded", Applied::NotLoaded),
            ("overridden", Applied::Overridden),
            ("reloadUnknown", Applied::ReloadUnknown),
        ] {
            let got = save_outcome(200, json!({"result": "saved", "applied": applied})).unwrap();
            // Missing flags read as the less reassuring value.
            assert_eq!(
                got,
                Outcome::Saved {
                    applied: want,
                    durable: false,
                    busy_after: true
                }
            );
        }
        assert!(save_outcome(200, json!({"result": "saved"})).is_err());
        assert!(save_outcome(200, json!({})).is_err());
        assert_eq!(
            save_outcome(409, json!({"code": "staleSettings"})).unwrap(),
            Outcome::Stale
        );
        for (code, msg) in [
            ("engineBusy", Msg::AccountDisconnectFirst),
            ("passwordRequired", Msg::AccountPasswordRequired),
            ("debugOn", Msg::AccountDebugOn),
            ("conflict", Msg::AccountConflict),
            ("adminKeyRequired", Msg::AccountAdminKeyRequired),
            ("notManaged", Msg::AccountExternal),
            ("debugAtStartup", Msg::AccountDebugAtStartup),
            ("autoConnect", Msg::AccountAutoConnect),
        ] {
            assert_eq!(
                save_outcome(409, json!({"code": code, "error": "e"})).unwrap(),
                Outcome::Refused(msg)
            );
        }
        let err = save_outcome(401, json!({"error": "Not authenticated"})).unwrap_err();
        assert!(err.is_unauthorized());
        let lost = ApiError {
            status: None,
            message: "network".into(),
        };
        assert_eq!(failed_save(&lost), Some(Outcome::Unknown));
        assert_eq!(
            failed_save(&ApiError {
                status: Some(500),
                message: "x".into()
            }),
            None
        );
    }

    #[test]
    fn every_reason_has_a_message_and_saved_results_name_their_limits() {
        for code in [
            "notManaged",
            "originNotManaged",
            "notConfigured",
            "keyNotInFile",
            "fileUnavailable",
            "fileUnsafe",
            "fileFormat",
            "unsupported",
            "debugOn",
            "debugAtStartup",
            "autoConnect",
            "configWatchOff",
            "overridden",
            "engineBusy",
            "conflict",
            "foreignBackup",
            "passwordRequired",
            "invalidUsername",
            "invalidPassword",
            "adminKeyRequired",
            "keyRejected",
            "noAnswer",
            "unexpected",
            "outboundOff",
        ] {
            assert!(reason_msg(code).is_some(), "{code}");
        }
        assert_eq!(reason_msg("other"), None);
        assert_eq!(
            saved_msgs(
                Applied::PasswordUnverified { reload_seen: true },
                true,
                false
            ),
            [Msg::AccountSavedUsernameShown]
        );
        assert_eq!(
            saved_msgs(Applied::NotLoaded, false, true),
            [
                Msg::AccountSavedNotLoaded,
                Msg::AccountNotDurable,
                Msg::AccountBusyAfterSave
            ]
        );
        assert_eq!(
            saved_msgs(Applied::Overridden, true, false),
            [Msg::AccountSavedOverridden]
        );
        // A password-only change: never presented as in effect, whatever the flag says.
        for applied in [
            Applied::ReloadUnknown,
            Applied::PasswordUnverified { reload_seen: false },
        ] {
            assert_eq!(
                saved_msgs(applied, true, false),
                [Msg::AccountSavedReloadUnknown]
            );
        }
    }

    #[test]
    fn the_reload_unknown_message_says_the_old_password_may_still_be_used() {
        use crate::i18n::Locale;
        let en = Msg::AccountSavedReloadUnknown.text(Locale::En);
        assert!(en.contains("previous password"), "{en}");
        assert!(en.contains("does not prove"), "{en}");
        let pl = Msg::AccountSavedReloadUnknown.text(Locale::Pl);
        assert!(pl.contains("poprzedniego hasła"), "{pl}");
        assert!(pl.contains("nie dowodzi"), "{pl}");
        for msg in [
            Msg::AccountSavedUsernameShown,
            Msg::AccountSavedReloadUnknown,
        ] {
            let en = msg.text(Locale::En);
            assert!(!en.contains("new password works"), "{en}");
        }
    }
}
