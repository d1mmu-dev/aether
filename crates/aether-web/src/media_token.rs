//! The token media URLs carry (M8, D-389). `<audio>` and `<img>` cannot send a header, so a
//! stream or cover URL holds its credential in `?token=`. A URL leaks (history, logs,
//! `Referer`), so it carries a stream token from `POST /api/auth/stream-ticket`: it reaches media
//! and nothing else, and lives 6 h. The server takes no other kind from a URL.
//!
//! The token is kept per access token (a new sign-in, profile or password makes it stale) and in
//! storage, so a reload within its life needs no request. It is renewed once less than half is
//! left, so a URL handed to `<audio>` stays valid for at least 3 h of seeking.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde::{Deserialize, Serialize};

use crate::auth::Storage;

pub const STORAGE_KEY: &str = "aether-web.media";
const TICKET_PATH: &str = "/api/auth/stream-ticket";
/// Renew once less than this is left.
const RENEW_LEFT_MS: u64 = 3 * 3600 * 1000;
/// Never put a token with less than this left into a URL.
const MIN_LEFT_MS: u64 = 5 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Stored {
    token: String,
    expires_at: u64,
    /// The end of the access token it was issued for (its signature).
    owner: String,
}

/// The part of an access token that names it: its signature, after the last dot.
fn owner_of(access: &str) -> String {
    access.rsplit('.').next().unwrap_or(access).to_owned()
}

#[derive(Clone)]
pub struct MediaTokens {
    current: Rc<RefCell<Option<Stored>>>,
    fetching: Rc<Cell<bool>>,
    storage: Rc<dyn Storage>,
}

impl MediaTokens {
    pub fn new(storage: Rc<dyn Storage>) -> Self {
        let current = storage
            .get(STORAGE_KEY)
            .and_then(|raw| serde_json::from_str::<Stored>(&raw).ok());
        Self {
            current: Rc::new(RefCell::new(current)),
            fetching: Rc::new(Cell::new(false)),
            storage,
        }
    }

    /// The token to put into a media URL for `access` at `now_ms`, if a usable one is held.
    pub fn for_url(&self, access: &str, now_ms: u64) -> Option<String> {
        let owner = owner_of(access);
        self.current
            .borrow()
            .as_ref()
            .filter(|s| s.owner == owner && s.expires_at > now_ms + MIN_LEFT_MS)
            .map(|s| s.token.clone())
    }

    /// Whether a new token should be asked for.
    pub fn needs_renewal(&self, access: &str, now_ms: u64) -> bool {
        let owner = owner_of(access);
        !self
            .current
            .borrow()
            .as_ref()
            .is_some_and(|s| s.owner == owner && s.expires_at > now_ms + RENEW_LEFT_MS)
    }

    pub fn store(&self, access: &str, token: String, expires_in_secs: u64, now_ms: u64) {
        let stored = Stored {
            token,
            expires_at: now_ms + expires_in_secs * 1000,
            owner: owner_of(access),
        };
        if let Ok(raw) = serde_json::to_string(&stored) {
            self.storage.set(STORAGE_KEY, &raw);
        }
        *self.current.borrow_mut() = Some(stored);
    }

    pub fn clear(&self) {
        self.storage.remove(STORAGE_KEY);
        *self.current.borrow_mut() = None;
    }

    /// Asks the server for a token when the held one is missing, stale or past half its life.
    /// One request at a time; a caller arriving during it waits for it (at most 5 s). A failure
    /// leaves the URLs without a token (the media then answer 401), never with the access token.
    pub async fn ensure(&self, access: &str) {
        let driver = vertigo::get_driver();
        if !driver.is_browser() || !self.needs_renewal(access, driver.utc_now()) {
            return;
        }
        if self.fetching.replace(true) {
            for _ in 0..200 {
                driver.sleep(25).await;
                if !self.fetching.get() {
                    return;
                }
            }
            return;
        }
        let reply = vertigo::RequestBuilder::new(vertigo::FetchMethod::POST, TICKET_PATH)
            .bearer_auth(vertigo::Value::new(Some(access.to_owned())).to_computed())
            .call()
            .await
            .into(|status, body| match body {
                vertigo::ResponseBody::Json(json) => Some(Ok((status, json))),
                vertigo::ResponseBody::Text(_) => None,
            });
        if let Ok((200, json)) = reply
            && let Ok(ticket) = crate::api::codec::decode::<Ticket>(json)
        {
            self.store(access, ticket.token, ticket.expires_in, driver.utc_now());
        }
        self.fetching.set(false);
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ticket {
    token: String,
    expires_in: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::MemoryStorage;

    const H: u64 = 3600 * 1000;

    #[test]
    fn a_token_serves_its_own_access_token_until_five_minutes_before_it_ends() {
        let tokens = MediaTokens::new(Rc::new(MemoryStorage::default()));
        assert_eq!(tokens.for_url("a.b.sig1", 0), None);
        tokens.store("a.b.sig1", "media".into(), 6 * 3600, 0);
        assert_eq!(tokens.for_url("a.b.sig1", 5 * H).as_deref(), Some("media"));
        assert_eq!(tokens.for_url("a.b.sig1", 6 * H - 4 * 60 * 1000), None);
        // A new sign-in, profile or password: another access token.
        assert_eq!(tokens.for_url("a.b.sig2", 0), None);
    }

    #[test]
    fn renewal_starts_when_less_than_half_is_left() {
        let tokens = MediaTokens::new(Rc::new(MemoryStorage::default()));
        assert!(tokens.needs_renewal("x.sig", 0));
        tokens.store("x.sig", "media".into(), 6 * 3600, 0);
        assert!(!tokens.needs_renewal("x.sig", 3 * H - 1));
        assert!(tokens.needs_renewal("x.sig", 3 * H));
        assert!(tokens.needs_renewal("y.other", 0));
    }

    #[test]
    fn a_reload_keeps_the_token_and_clearing_drops_it() {
        let storage: Rc<dyn Storage> = Rc::new(MemoryStorage::default());
        MediaTokens::new(storage.clone()).store("x.sig", "media".into(), 6 * 3600, 0);
        let reloaded = MediaTokens::new(storage.clone());
        assert_eq!(reloaded.for_url("x.sig", H).as_deref(), Some("media"));
        reloaded.clear();
        assert_eq!(MediaTokens::new(storage).for_url("x.sig", H), None);
    }
}
