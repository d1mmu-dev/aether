//! Admin-only server settings (`/api/system-settings`); this slice edits only the slskd connection
//! (M7 Task 5).
//!
//! The server is authoritative for the stored pair (D-291): a blank key keeps the stored one, `null`
//! removes it, and a changed address without a fresh key removes the old key. Its POST answers with
//! unrelated fields, so a save is always followed by a fresh GET before anything is shown as saved.
//!
//! The typed key lives only in [`SlskdForm`] (page memory) and in the JSON bodies built here. It is
//! never put into a URL, storage, a toast or `Debug` output.

use super::client::{ApiClient, ApiError};
use crate::i18n::Msg;
use serde::Deserialize;
use serde_json::{Map, Value};

pub const PATH: &str = "/api/system-settings";
pub const TEST_SOULSEEK_PATH: &str = "/api/system-settings/test-soulseek";

/// What the server reports as stored. The key itself is never returned.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SlskdSaved {
    #[serde(rename = "soulseekEnabled", default)]
    pub enabled: bool,
    #[serde(rename = "slskdUrl", default)]
    pub url: String,
    #[serde(rename = "hasSlskdApiKey", default)]
    pub has_key: bool,
}

/// The edited values. Deliberately no `Debug`: `key` is a credential.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SlskdForm {
    pub enabled: bool,
    pub url: String,
    /// A fresh key; empty means "keep the stored one".
    pub key: String,
    /// Remove the stored key on save (wins over a typed key).
    pub clear_key: bool,
}

impl SlskdForm {
    pub fn from_saved(saved: &SlskdSaved) -> Self {
        Self {
            enabled: saved.enabled,
            url: saved.url.clone(),
            key: String::new(),
            clear_key: false,
        }
    }

    fn fresh_key(&self) -> Option<&str> {
        Some(self.key.trim()).filter(|k| !k.is_empty() && !self.clear_key)
    }
}

/// The POST body for a save: the switch, the address (`null` when blank) and the key only when it
/// changes (`null` removes it, a blank one is omitted so the stored key is kept).
pub fn save_body(form: &SlskdForm) -> Value {
    let mut body = Map::new();
    body.insert("soulseekEnabled".into(), Value::Bool(form.enabled));
    let url = form.url.trim();
    let url = if url.is_empty() {
        Value::Null
    } else {
        Value::String(url.into())
    };
    body.insert("slskdUrl".into(), url);
    if form.clear_key {
        body.insert("slskdApiKey".into(), Value::Null);
    } else if let Some(key) = form.fresh_key() {
        body.insert("slskdApiKey".into(), Value::String(key.into()));
    }
    Value::Object(body)
}

/// The body for a connection test of the form as edited: always the edited address, a key only when
/// one was typed. The server sends its stored key only to the stored address, so a pending removal
/// cannot be expressed and must be saved first.
pub fn test_body(form: &SlskdForm) -> Result<Value, Msg> {
    let url = form.url.trim();
    if url.is_empty() {
        return Err(Msg::SlskdUrlRequired);
    }
    if form.clear_key {
        return Err(Msg::SlskdSaveBeforeTest);
    }
    let mut body = Map::new();
    body.insert("mode".into(), Value::String("slskd".into()));
    body.insert("slskdUrl".into(), Value::String(url.into()));
    if let Some(key) = form.fresh_key() {
        body.insert("slskdApiKey".into(), Value::String(key.into()));
    }
    Ok(Value::Object(body))
}

/// Whether saving the form will remove the stored key because the address changes without a fresh
/// key. Compared as typed (trimmed); the server's normalization may still find two spellings equal.
pub fn drops_saved_key(saved: &SlskdSaved, form: &SlskdForm) -> bool {
    saved.has_key && !form.clear_key && form.fresh_key().is_none() && form.url.trim() != saved.url
}

/// The server-wide podcast chart country as stored (`GET`), lowercase; the server's default when
/// absent or blank.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ChartCountry {
    #[serde(rename = "podcastChartCountry", default)]
    pub code: String,
}

impl ChartCountry {
    pub fn normalized(&self) -> String {
        let code = self.code.trim().to_lowercase();
        if code.is_empty() {
            crate::country::DEFAULT.to_owned()
        } else {
            code
        }
    }
}

/// The POST body that changes only the chart country.
pub fn chart_country_body(code: &str) -> Value {
    let mut body = Map::new();
    body.insert(
        "podcastChartCountry".into(),
        Value::String(code.trim().to_lowercase()),
    );
    Value::Object(body)
}

#[derive(Deserialize)]
struct TestAnswer {
    #[serde(default)]
    success: bool,
}

pub async fn load(client: &ApiClient) -> Result<SlskdSaved, ApiError> {
    client.get(PATH).await
}

/// Saves. The reply carries unrelated fields, so callers read the stored state back with [`load`].
pub async fn save(client: &ApiClient, form: &SlskdForm) -> Result<(), ApiError> {
    client.post::<_, Value>(PATH, &save_body(form)).await?;
    Ok(())
}

pub async fn load_chart_country(client: &ApiClient) -> Result<String, ApiError> {
    let stored: ChartCountry = client.get(PATH).await?;
    Ok(stored.normalized())
}

/// Saves the chart country; its reply carries unrelated fields and is not read.
pub async fn save_chart_country(client: &ApiClient, code: &str) -> Result<(), ApiError> {
    client
        .post::<_, Value>(PATH, &chart_country_body(code))
        .await?;
    Ok(())
}

/// `Ok(true)` for the server's success answer; a failure carries the server's message as received.
pub async fn test(client: &ApiClient, body: &Value) -> Result<bool, ApiError> {
    let answer: TestAnswer = client.post(TEST_SOULSEEK_PATH, body).await?;
    Ok(answer.success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn saved(url: &str, has_key: bool) -> SlskdSaved {
        SlskdSaved {
            enabled: true,
            url: url.into(),
            has_key,
        }
    }

    #[test]
    fn get_answer_is_read_without_any_key_material() {
        let s: SlskdSaved = serde_json::from_value(json!({
            "registrationOpen": false, "soulseekEnabled": true, "slskdUrl": "http://slskd:5030",
            "slskdApiKey": "", "hasSlskdApiKey": true, "fanartApiKey": ""
        }))
        .unwrap();
        assert_eq!(s, saved("http://slskd:5030", true));
        let form = SlskdForm::from_saved(&s);
        assert!(form.enabled);
        assert_eq!(form.url, "http://slskd:5030");
        assert!(form.key.is_empty() && !form.clear_key);
    }

    #[test]
    fn blank_key_is_omitted_so_the_stored_key_is_kept() {
        let form = SlskdForm {
            enabled: true,
            url: " http://slskd:5030 ".into(),
            key: "   ".into(),
            clear_key: false,
        };
        assert_eq!(
            save_body(&form),
            json!({"soulseekEnabled": true, "slskdUrl": "http://slskd:5030"})
        );
    }

    #[test]
    fn fresh_key_is_sent_trimmed_and_clear_sends_null() {
        let mut form = SlskdForm {
            enabled: false,
            url: "http://slskd:5030".into(),
            key: " k3y ".into(),
            clear_key: false,
        };
        assert_eq!(save_body(&form)["slskdApiKey"], json!("k3y"));
        // Removal wins over anything typed.
        form.clear_key = true;
        assert_eq!(
            save_body(&form),
            json!({"soulseekEnabled": false, "slskdUrl": "http://slskd:5030", "slskdApiKey": null})
        );
    }

    #[test]
    fn blank_address_is_sent_as_null() {
        let form = SlskdForm {
            url: "  ".into(),
            ..SlskdForm::default()
        };
        assert_eq!(
            save_body(&form),
            json!({"soulseekEnabled": false, "slskdUrl": null})
        );
    }

    #[test]
    fn test_body_names_the_edited_address_and_only_a_typed_key() {
        let mut form = SlskdForm {
            enabled: false,
            url: " http://new:5030 ".into(),
            key: String::new(),
            clear_key: false,
        };
        assert_eq!(
            test_body(&form).unwrap(),
            json!({"mode": "slskd", "slskdUrl": "http://new:5030"})
        );
        form.key = " k ".into();
        assert_eq!(
            test_body(&form).unwrap(),
            json!({"mode": "slskd", "slskdUrl": "http://new:5030", "slskdApiKey": "k"})
        );
    }

    #[test]
    fn test_needs_an_address_and_cannot_express_a_pending_removal() {
        let form = SlskdForm {
            url: " ".into(),
            ..SlskdForm::default()
        };
        assert_eq!(test_body(&form).err(), Some(Msg::SlskdUrlRequired));
        // The server would fall back to the stored key for the stored address.
        let form = SlskdForm {
            url: "http://slskd:5030".into(),
            clear_key: true,
            ..SlskdForm::default()
        };
        assert_eq!(test_body(&form).err(), Some(Msg::SlskdSaveBeforeTest));
    }

    #[test]
    fn a_new_address_without_a_fresh_key_drops_the_saved_key() {
        let s = saved("http://slskd:5030", true);
        let mut form = SlskdForm::from_saved(&s);
        assert!(!drops_saved_key(&s, &form));
        form.url = "http://other:5030".into();
        assert!(drops_saved_key(&s, &form));
        form.key = "fresh".into();
        assert!(!drops_saved_key(&s, &form));
        form.key.clear();
        form.clear_key = true;
        assert!(!drops_saved_key(&s, &form), "removal is already explicit");
        form.clear_key = false;
        form.url = " http://slskd:5030 ".into();
        assert!(
            !drops_saved_key(&s, &form),
            "surrounding spaces are not a change"
        );
        assert!(!drops_saved_key(
            &saved("http://slskd:5030", false),
            &SlskdForm {
                url: "http://other:5030".into(),
                ..SlskdForm::default()
            }
        ));
    }

    #[test]
    fn paths_carry_no_query_and_no_secret() {
        assert_eq!(PATH, "/api/system-settings");
        assert_eq!(TEST_SOULSEEK_PATH, "/api/system-settings/test-soulseek");
        assert!(!PATH.contains('?') && !TEST_SOULSEEK_PATH.contains('?'));
    }

    #[test]
    fn chart_country_is_read_lowercase_with_the_server_default() {
        let read = |v: serde_json::Value| {
            serde_json::from_value::<ChartCountry>(v)
                .unwrap()
                .normalized()
        };
        assert_eq!(
            read(json!({"podcastChartCountry": "pl", "slskdUrl": ""})),
            "pl"
        );
        assert_eq!(read(json!({"podcastChartCountry": " DE "})), "de");
        assert_eq!(read(json!({"podcastChartCountry": ""})), "us");
        assert_eq!(read(json!({"registrationOpen": true})), "us");
    }

    #[test]
    fn chart_country_save_sends_only_that_field_lowercase() {
        assert_eq!(
            chart_country_body(" PL "),
            json!({"podcastChartCountry": "pl"})
        );
        assert_eq!(
            chart_country_body("gb"),
            json!({"podcastChartCountry": "gb"})
        );
    }
}
