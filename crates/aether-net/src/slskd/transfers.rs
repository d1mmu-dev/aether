//! Bounded single-file transfer operations, verified against slskd 0.26.2 REST sources.
//! No polling worker or automatic POST retry; a failed creation answer is ambiguous.
use super::{SlskdApiKey, SlskdUrl};
use reqwest::{Method, StatusCode, header::HeaderValue};
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

const MAX_REPLY_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferError {
    InvalidRequest,
    Disabled,
    Refused,
    Rejected,
    NotFound,
    Throttled,
    Unexpected,
    NoAnswer,
    /// The POST may have reached slskd. Reconcile using the same batch id, never resubmit blindly.
    AmbiguousCreate,
}

#[derive(Clone)]
pub struct BatchRequest {
    id: Uuid,
    username: String,
    filename: String,
    size: i64,
}
impl BatchRequest {
    pub fn new(id: Uuid, username: &str, filename: &str, size: u64) -> Result<Self, TransferError> {
        if id.is_nil()
            || username.trim().is_empty()
            || username.len() > 255
            || matches!(username, "." | "..")
            || username.chars().any(char::is_control)
            || filename.trim().is_empty()
            || filename.len() > 1024
            || filename.chars().any(char::is_control)
            || size == 0
            || size > i64::MAX as u64
        {
            return Err(TransferError::InvalidRequest);
        }
        Ok(Self {
            id,
            username: username.into(),
            filename: filename.into(),
            size: size as i64,
        })
    }
    pub fn id(&self) -> Uuid {
        self.id
    }
    /// Relative slskd destination, unique to this request; not a local absolute path.
    pub fn source_directory(&self) -> String {
        self.id.hyphenated().to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transfer {
    pub id: Uuid,
    /// Bounded upstream state text; not a guarantee that the completed file has been ingested.
    pub state: String,
    pub bytes_transferred: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateResult {
    Enqueued(Transfer),
    Failed,
    Duplicate,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WireTransfer {
    id: Uuid,
    batch_id: Uuid,
    username: String,
    filename: String,
    size: i64,
    #[serde(default)]
    bytes_transferred: i64,
    state: String,
}
impl WireTransfer {
    fn checked(self, req: &BatchRequest) -> Result<Transfer, TransferError> {
        if self.id.is_nil()
            || self.batch_id != req.id
            || self.username != req.username
            || self.filename != req.filename
            || self.size != req.size
            || self.bytes_transferred < 0
            || self.bytes_transferred > self.size
            || self.state.trim().is_empty()
            || self.state.len() > 128
            || self.state.chars().any(char::is_control)
        {
            return Err(TransferError::Unexpected);
        }
        Ok(Transfer {
            id: self.id,
            state: self.state,
            bytes_transferred: self.bytes_transferred as u64,
        })
    }
}
#[derive(Deserialize)]
struct WireBatch {
    id: Uuid,
    username: String,
    transfers: Vec<WireTransfer>,
}
impl WireBatch {
    fn checked(mut self, req: &BatchRequest) -> Result<Option<Transfer>, TransferError> {
        if self.id != req.id || self.username != req.username || self.transfers.len() > 1 {
            return Err(TransferError::Unexpected);
        }
        self.transfers.pop().map(|t| t.checked(req)).transpose()
    }
}
#[derive(Deserialize)]
struct WireFailure {
    filename: String,
}
#[derive(Deserialize)]
struct WireCreation {
    batch: WireBatch,
    failures: Vec<WireFailure>,
}

/// One captured origin/key. No Debug implementation: headers and HTTP client stay private.
pub struct TransferClient {
    url: SlskdUrl,
    key: Option<HeaderValue>,
    http: reqwest::Client,
    deny_real: bool,
    timeout: Duration,
}
impl TransferClient {
    fn new(
        url: &SlskdUrl,
        key: Option<&SlskdApiKey>,
        deny: bool,
        timeout: Duration,
    ) -> Result<Self, TransferError> {
        if crate::guard::refuses(&url.application(), deny) {
            return Err(TransferError::Refused);
        }
        let http = super::client(timeout).ok_or(TransferError::NoAnswer)?;
        let key = super::key_header(key).map_err(|_| TransferError::InvalidRequest)?;
        Ok(Self {
            url: url.clone(),
            key,
            http,
            deny_real: deny,
            timeout,
        })
    }

    /// Fixed route segments with dynamic segments encoded exactly once. Deadline includes body reads.
    async fn request(
        &self,
        method: Method,
        segments: &[&str],
        body: Option<Value>,
    ) -> Result<(StatusCode, Vec<u8>), TransferError> {
        let mut target = self.url.0.clone();
        target
            .path_segments_mut()
            .map_err(|_| TransferError::InvalidRequest)?
            .clear()
            .extend(["api", "v0", "transfers", "downloads"])
            .extend(segments.iter().copied());
        if crate::guard::refuses(&target, self.deny_real) {
            return Err(TransferError::Refused);
        }
        let run = async {
            let mut rb = super::with_key(self.http.request(method, target), &self.key)
                .header(reqwest::header::ACCEPT, "application/json");
            if let Some(body) = body {
                rb = rb.json(&body);
            }
            let res = rb.send().await.map_err(|_| TransferError::NoAnswer)?;
            let status = res.status();
            // Error bodies are untrusted and irrelevant: neither read nor echo them.
            let bytes = if status.is_success() {
                super::read_capped(res, MAX_REPLY_BYTES)
                    .await
                    .map_err(|e| match e {
                        super::BodyError::Timeout => TransferError::NoAnswer,
                        _ => TransferError::Unexpected,
                    })?
            } else {
                Vec::new()
            };
            Ok((status, bytes))
        };
        tokio::time::timeout(self.timeout, run)
            .await
            .map_err(|_| TransferError::NoAnswer)?
    }

    fn status(status: StatusCode) -> Result<(), TransferError> {
        match status.as_u16() {
            200..=299 => Ok(()),
            401 | 403 => Err(TransferError::Rejected),
            404 => Err(TransferError::NotFound),
            429 => Err(TransferError::Throttled),
            _ => Err(TransferError::Unexpected),
        }
    }

    /// Sends exactly one creation POST. Even a malformed success answer may have enqueued work.
    pub async fn create(&self, req: &BatchRequest) -> Result<CreateResult, TransferError> {
        let body = json!({"id":req.id,"username":req.username,
            "files":[{"filename":req.filename,"size":req.size}],
            "options":{"destination":req.source_directory()}});
        let (status, bytes) = self
            .request(Method::POST, &["batches"], Some(body))
            .await
            .map_err(|e| {
                if e == TransferError::Refused {
                    e
                } else {
                    TransferError::AmbiguousCreate
                }
            })?;
        match status.as_u16() {
            409 => return Ok(CreateResult::Duplicate),
            401 | 403 => return Err(TransferError::Rejected),
            429 => return Err(TransferError::Throttled),
            200 | 201 | 207 => {}
            _ => return Err(TransferError::AmbiguousCreate),
        }
        let answer: WireCreation =
            serde_json::from_slice(&bytes).map_err(|_| TransferError::AmbiguousCreate)?;
        if answer.failures.len() > 1 || answer.failures.iter().any(|f| f.filename != req.filename) {
            return Err(TransferError::AmbiguousCreate);
        }
        let transfer = answer
            .batch
            .checked(req)
            .map_err(|_| TransferError::AmbiguousCreate)?;
        match (transfer, answer.failures.is_empty(), status.as_u16()) {
            (Some(t), true, 201 | 207) => Ok(CreateResult::Enqueued(t)),
            (None, false, 200 | 207) => Ok(CreateResult::Failed),
            _ => Err(TransferError::AmbiguousCreate),
        }
    }

    /// An empty existing batch is NOT permission to repeat its creation.
    pub async fn batch(&self, req: &BatchRequest) -> Result<Option<Transfer>, TransferError> {
        let id = req.id.hyphenated().to_string();
        let (status, bytes) = self.request(Method::GET, &["batches", &id], None).await?;
        Self::status(status)?;
        let batch: WireBatch =
            serde_json::from_slice(&bytes).map_err(|_| TransferError::Unexpected)?;
        batch.checked(req)
    }

    pub async fn transfer(&self, req: &BatchRequest, id: Uuid) -> Result<Transfer, TransferError> {
        if id.is_nil() {
            return Err(TransferError::InvalidRequest);
        }
        let id_text = id.hyphenated().to_string();
        let (status, bytes) = self
            .request(Method::GET, &[&req.username, &id_text], None)
            .await?;
        Self::status(status)?;
        let transfer: WireTransfer =
            serde_json::from_slice(&bytes).map_err(|_| TransferError::Unexpected)?;
        let transfer = transfer.checked(req)?;
        if transfer.id != id {
            return Err(TransferError::Unexpected);
        }
        Ok(transfer)
    }

    /// Cancel this UUID only. Absence is already cancelled/removed; no peer-wide fallback.
    pub async fn cancel(&self, req: &BatchRequest, id: Uuid) -> Result<(), TransferError> {
        if id.is_nil() {
            return Err(TransferError::InvalidRequest);
        }
        let id = id.hyphenated().to_string();
        let (status, _) = self
            .request(Method::DELETE, &[&req.username, &id], None)
            .await?;
        if status == StatusCode::NOT_FOUND {
            return Ok(());
        }
        Self::status(status)
    }
}
impl crate::Net {
    pub fn slskd_transfers(
        &self,
        url: &SlskdUrl,
        key: Option<&SlskdApiKey>,
    ) -> Result<TransferClient, TransferError> {
        let live = self.live.as_ref().ok_or(TransferError::Disabled)?;
        TransferClient::new(url, key, live.cfg.deny_real, super::CHECK_TIMEOUT)
    }
}

#[cfg(test)]
#[path = "transfers_tests.rs"]
mod tests;
