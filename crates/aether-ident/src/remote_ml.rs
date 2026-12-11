//! The hub's side of remote machine learning (M12, D-395), modelled on Immich's
//! `MachineLearningRepository`: an ordered list of server URLs from Settings, a health check of each
//! every [`CHECK_EVERY`], and inference sent to the first healthy server; a server that fails is
//! marked unhealthy and the next one is tried. Unlike Immich, when no remote server answers the hub
//! computes locally (its GPU, else the CPU), so analysis never stops; the error stays visible in
//! Settings and as an administrator alert until the server answers again.

use std::sync::RwLock;
use std::time::Duration;

use aether_ml::clap::CLAP_EMBEDDING_DIM;
use aether_ml::onnx::OnnxModel;
use aether_ml::remote::{self, Info};
use reqwest::Url;
use serde::Serialize;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

/// How often every server is checked.
pub const CHECK_EVERY: Duration = Duration::from_secs(30);
/// How long a health check waits.
const PING_TIMEOUT: Duration = Duration::from_secs(3);
/// How long one inference request waits (five windows on a busy CPU server stay well below it).
const INFER_TIMEOUT: Duration = Duration::from_secs(120);
/// How long an idle connection to an ML server is kept. Below the server's header-read timeout
/// (`aether_server::serve::HEADER_READ_TIMEOUT`, 30 s), which closes idle connections: reusing
/// one at that moment failed the 30 s health check with "error sending request".
pub const POOL_IDLE: Duration = Duration::from_secs(20);
/// Upload, decode and analysis of one whole file.
const FILE_TIMEOUT: Duration = Duration::from_secs(600);
/// The CLAP outputs of a whole file: 512 windows is far past any track's count.
const MAX_FILE_ANSWER: usize = 512 * CLAP_EMBEDDING_DIM * 4;
/// The largest `/ping` answer read (a real one is about 200 bytes).
const MAX_PING_BYTES: usize = 16 * 1024;
/// The largest error answer read.
const MAX_ERROR_BYTES: usize = 4 * 1024;

/// The body of `response`, refused once it passes `limit` bytes: a broken or hostile server
/// cannot make the hub buffer more than it asked for.
async fn read_at_most(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(format!("the answer is larger than {limit} bytes"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(describe)? {
        if body.len() + chunk.len() > limit {
            return Err(format!("the answer is larger than {limit} bytes"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// A 401: the server wants another key than the one in Settings (or one at all).
pub const WRONG_KEY: &str = "the API key is missing or wrong";
/// The most servers a hub lists.
pub const MAX_URLS: usize = 10;

/// A server's state as the last check or request left it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    /// Not checked yet: tried like a healthy one.
    Unknown,
    Ok,
    Error,
}

/// One listed server, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerStatus {
    pub url: String,
    pub health: Health,
    /// Why it is not used, while [`Health::Error`].
    pub error: Option<String>,
    /// `cuda` or `cpu`, from its last health check.
    pub provider: Option<String>,
    /// Tracks it computed since this hub started.
    pub tracks: u64,
}

pub struct RemoteMl {
    client: reqwest::Client,
    servers: RwLock<Vec<ServerStatus>>,
    /// Sent as `Authorization: Bearer` to every listed server when set (Settings, optional).
    api_key: RwLock<Option<String>>,
    /// The hub's own model: a server running another one is never used.
    model_sha256: String,
    changed: Notify,
}

impl Default for RemoteMl {
    fn default() -> Self {
        Self {
            // An ML server answers small, known sizes itself: no redirect to follow and nothing
            // compressed to inflate (audit B-2).
            client: reqwest::Client::builder()
                .connect_timeout(PING_TIMEOUT)
                .pool_idle_timeout(POOL_IDLE)
                .redirect(reqwest::redirect::Policy::none())
                .no_gzip()
                .no_brotli()
                .no_zstd()
                .no_deflate()
                .build()
                .expect("a client without TLS settings always builds"),
            servers: RwLock::new(Vec::new()),
            api_key: RwLock::new(None),
            model_sha256: remote::hex(&OnnxModel::ClapAudio.expected_sha256()),
            changed: Notify::new(),
        }
    }
}

/// The URL list of a settings update, each an `http(s)` URL, without duplicates.
pub fn parse_urls(urls: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in urls.iter().map(|u| u.trim()).filter(|u| !u.is_empty()) {
        let url = Url::parse(raw).map_err(|_| format!("{raw:?} is not a URL"))?;
        if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
            return Err(format!("{raw:?} must be an http or https URL"));
        }
        if url.query().is_some() || url.fragment().is_some() {
            return Err(format!("{raw:?} must not have a query or fragment"));
        }
        let url = url.as_str().trim_end_matches('/').to_owned();
        if !out.contains(&url) {
            out.push(url);
        }
    }
    if out.len() > MAX_URLS {
        return Err(format!("at most {MAX_URLS} machine learning URLs"));
    }
    Ok(out)
}

fn endpoint(base: &str, path: &str) -> Option<Url> {
    Url::parse(&format!("{base}/")).ok()?.join(path).ok()
}

/// Shortens a `reqwest` error to what an administrator can act on.
fn describe(error: reqwest::Error) -> String {
    if error.is_timeout() {
        "no answer in time".into()
    } else if error.is_connect() {
        "cannot connect".into()
    } else {
        error.without_url().to_string()
    }
}

impl RemoteMl {
    /// Replaces the list; servers kept keep their state and count. Checked at once.
    pub fn set_urls(&self, urls: Vec<String>) {
        {
            let mut servers = self.servers.write().unwrap_or_else(|p| p.into_inner());
            let old = std::mem::take(&mut *servers);
            *servers = urls
                .into_iter()
                .map(|url| {
                    old.iter()
                        .find(|s| s.url == url)
                        .cloned()
                        .unwrap_or(ServerStatus {
                            url,
                            health: Health::Unknown,
                            error: None,
                            provider: None,
                            tracks: 0,
                        })
                })
                .collect();
        }
        self.changed.notify_one();
    }

    /// Replaces the API key; servers are checked again at once.
    pub fn set_api_key(&self, key: Option<String>) {
        *self.api_key.write().unwrap_or_else(|p| p.into_inner()) = key;
        self.changed.notify_one();
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match self
            .api_key
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .as_deref()
        {
            Some(key) => request.bearer_auth(key),
            None => request,
        }
    }

    pub fn statuses(&self) -> Vec<ServerStatus> {
        self.servers
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn is_configured(&self) -> bool {
        !self
            .servers
            .read()
            .unwrap_or_else(|p| p.into_inner())
            .is_empty()
    }

    /// Whether a listed server may be tried now (not marked down).
    pub fn has_candidate(&self) -> bool {
        self.statuses().iter().any(|s| s.health != Health::Error)
    }

    fn update(&self, url: &str, f: impl FnOnce(&mut ServerStatus)) {
        let mut servers = self.servers.write().unwrap_or_else(|p| p.into_inner());
        if let Some(server) = servers.iter_mut().find(|s| s.url == url) {
            let was = server.health;
            f(server);
            match (was, server.health) {
                (Health::Ok, Health::Error) | (Health::Unknown, Health::Error) => tracing::warn!(
                    url,
                    error = server.error.as_deref().unwrap_or(""),
                    "machine learning server is unavailable; analysis runs locally"
                ),
                (Health::Error | Health::Unknown, Health::Ok) => {
                    tracing::info!(url, "machine learning server is available")
                }
                _ => {}
            }
        }
    }

    fn fail(&self, url: &str, error: String) {
        self.update(url, |s| {
            s.health = Health::Error;
            s.error = Some(error);
        });
    }

    /// Asks one server what it runs.
    async fn ping(&self, url: &str) -> Result<Info, String> {
        let at = endpoint(url, remote::PING).ok_or("invalid URL")?;
        let response = self
            .authorize(self.client.get(at))
            .timeout(PING_TIMEOUT)
            .send()
            .await
            .map_err(describe)?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(WRONG_KEY.into());
        }
        if !response.status().is_success() {
            return Err(format!("answered HTTP {}", response.status().as_u16()));
        }
        let body = read_at_most(response, MAX_PING_BYTES).await?;
        let info: Info = serde_json::from_slice(&body)
            .map_err(|_| "not an Aether ML server (no valid /ping answer)".to_string())?;
        match info.mismatch(&self.model_sha256) {
            Some(why) => Err(why),
            None => Ok(info),
        }
    }

    /// Checks every listed server at once.
    pub async fn check_all(&self) {
        let urls: Vec<String> = self.statuses().into_iter().map(|s| s.url).collect();
        let results = futures::future::join_all(urls.iter().map(|url| self.ping(url))).await;
        for (url, result) in urls.iter().zip(results) {
            match result {
                Ok(info) => self.update(url, |s| {
                    s.health = Health::Ok;
                    s.error = None;
                    s.provider = Some(info.provider);
                }),
                Err(e) => self.fail(url, e),
            }
        }
    }

    /// Checks every [`CHECK_EVERY`], and at once after [`Self::set_urls`], until `shutdown`.
    pub fn spawn_checks(
        self: std::sync::Arc<Self>,
        shutdown: CancellationToken,
    ) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            loop {
                self.check_all().await;
                tokio::select! {
                    () = shutdown.cancelled() => return,
                    () = tokio::time::sleep(CHECK_EVERY) => {}
                    () = self.changed.notified() => {}
                }
            }
        })
    }

    /// The model outputs of `windows` mel windows from the first server that gives them, or
    /// `None` when none is listed or none answered (the caller then computes locally).
    pub async fn infer(
        &self,
        mel: &[f32],
        windows: usize,
    ) -> Option<Vec<[f32; CLAP_EMBEDDING_DIM]>> {
        let candidates: Vec<String> = self
            .statuses()
            .into_iter()
            .filter(|s| s.health != Health::Error)
            .map(|s| s.url)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let body = remote::encode(mel);
        for url in candidates {
            match self.post(&url, body.clone(), windows).await {
                Ok(out) => {
                    self.update(&url, |s| {
                        s.health = Health::Ok;
                        s.error = None;
                        s.tracks += 1;
                    });
                    return Some(out);
                }
                Err(e) => self.fail(&url, e),
            }
        }
        None
    }

    async fn post(
        &self,
        url: &str,
        body: Vec<u8>,
        windows: usize,
    ) -> Result<Vec<[f32; CLAP_EMBEDDING_DIM]>, String> {
        let at = endpoint(url, remote::CLAP_AUDIO).ok_or("invalid URL")?;
        let response = self
            .authorize(self.client.post(at))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(body)
            .timeout(INFER_TIMEOUT)
            .send()
            .await
            .map_err(describe)?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(WRONG_KEY.into());
        }
        let limit = if status.is_success() {
            windows * CLAP_EMBEDDING_DIM * 4
        } else {
            MAX_ERROR_BYTES
        };
        let bytes = read_at_most(response, limit).await?;
        if !status.is_success() {
            let text = String::from_utf8_lossy(&bytes);
            let text: String = text.chars().take(200).collect();
            return Err(format!("inference failed: HTTP {} {text}", status.as_u16()));
        }
        remote::decode_outputs(&bytes, windows).map_err(|e| format!("invalid answer: {e}"))
    }

    /// The answer of the first healthy server that takes the whole `file` on `route`, at most
    /// `limit` bytes. `None` when none is listed or answered, or when the server could not
    /// decode this file (422; the server stays in use and the caller analyses the file itself).
    async fn file_answer(
        &self,
        route: &str,
        file: &[u8],
        ext: Option<&str>,
        limit: usize,
    ) -> Option<Vec<u8>> {
        if file.len() > remote::MAX_FILE_BYTES {
            return None;
        }
        let candidates: Vec<String> = self
            .statuses()
            .into_iter()
            .filter(|s| s.health != Health::Error)
            .map(|s| s.url)
            .collect();
        for url in candidates {
            match self.post_file(&url, route, file, ext, limit).await {
                Ok(Ok(answer)) => {
                    self.update(&url, |s| {
                        s.health = Health::Ok;
                        s.error = None;
                        // One count per track: the CLAP route, not the DSP one.
                        if route == remote::CLAP_FILE {
                            s.tracks += 1;
                        }
                    });
                    return Some(answer);
                }
                Ok(Err(why)) => {
                    tracing::debug!(url, why, "the ML server could not decode this file");
                    return None;
                }
                Err(e) => self.fail(&url, e),
            }
        }
        None
    }

    /// `Ok(Err(..))`: the server refused this file (422). `Err`: the server failed.
    async fn post_file(
        &self,
        url: &str,
        route: &str,
        file: &[u8],
        ext: Option<&str>,
        limit: usize,
    ) -> Result<Result<Vec<u8>, String>, String> {
        let mut at = endpoint(url, route).ok_or("invalid URL")?;
        if let Some(ext) = ext.and_then(remote::file_ext) {
            at.query_pairs_mut().append_pair("ext", &ext);
        }
        let response = self
            .authorize(self.client.post(at))
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(file.to_vec())
            .timeout(FILE_TIMEOUT)
            .send()
            .await
            .map_err(describe)?;
        let status = response.status();
        if status == reqwest::StatusCode::UNAUTHORIZED {
            return Err(WRONG_KEY.into());
        }
        let ok = status.is_success();
        let bytes = read_at_most(response, if ok { limit } else { MAX_ERROR_BYTES }).await?;
        if ok {
            return Ok(Ok(bytes));
        }
        let text: String = String::from_utf8_lossy(&bytes).chars().take(200).collect();
        if status == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            return Ok(Err(text));
        }
        Err(format!("analysis failed: HTTP {} {text}", status.as_u16()))
    }

    /// The raw CLAP outputs of the windows of an encoded `file`, from a blocking thread.
    pub fn clap_file_blocking(
        &self,
        file: &[u8],
        ext: Option<&str>,
    ) -> Option<Vec<[f32; CLAP_EMBEDDING_DIM]>> {
        let answer =
            self.blocking(self.file_answer(remote::CLAP_FILE, file, ext, MAX_FILE_ANSWER))?;
        let windows = answer.len() / (CLAP_EMBEDDING_DIM * 4);
        if windows == 0 {
            return None;
        }
        remote::decode_outputs(&answer, windows).ok()
    }

    /// The DSP readings of an encoded `file`, from a blocking thread.
    pub fn dsp_file_blocking(&self, file: &[u8], ext: Option<&str>) -> Option<remote::DspAnswer> {
        let answer =
            self.blocking(self.file_answer(remote::DSP_FILE, file, ext, MAX_PING_BYTES))?;
        serde_json::from_slice(&answer).ok()
    }

    fn blocking<T>(&self, work: impl std::future::Future<Output = Option<T>>) -> Option<T> {
        if !self.is_configured() {
            return None;
        }
        tokio::runtime::Handle::try_current().ok()?.block_on(work)
    }

    /// [`Self::infer`] from a blocking thread inside the runtime; `None` outside one.
    pub fn infer_blocking(
        &self,
        mel: &[f32],
        windows: usize,
    ) -> Option<Vec<[f32; CLAP_EMBEDDING_DIM]>> {
        if !self.is_configured() {
            return None;
        }
        let handle = tokio::runtime::Handle::try_current().ok()?;
        handle.block_on(self.infer(mel, windows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_checked_normalised_and_deduplicated() {
        let ok = parse_urls(&[
            " http://gpu:3033/ ".into(),
            "".into(),
            "https://ml.example/aether".into(),
            "http://gpu:3033".into(),
        ])
        .unwrap();
        assert_eq!(ok, ["http://gpu:3033", "https://ml.example/aether"]);
        assert!(parse_urls(&["gpu:3033".into()]).is_err());
        assert!(parse_urls(&["ftp://gpu".into()]).is_err());
        assert!(parse_urls(&["http://gpu?x=1".into()]).is_err());
        let many: Vec<String> = (0..=MAX_URLS).map(|i| format!("http://h{i}")).collect();
        assert!(parse_urls(&many).is_err());
        assert_eq!(
            endpoint("https://ml.example/aether", remote::PING)
                .unwrap()
                .as_str(),
            "https://ml.example/aether/ping"
        );
    }

    #[test]
    fn a_new_list_keeps_the_state_of_servers_still_listed() {
        let ml = RemoteMl::default();
        ml.set_urls(vec!["http://a".into(), "http://b".into()]);
        ml.fail("http://a", "cannot connect".into());
        ml.set_urls(vec!["http://c".into(), "http://a".into()]);
        let s = ml.statuses();
        assert_eq!(s.len(), 2);
        assert_eq!(
            (s[0].url.as_str(), s[0].health),
            ("http://c", Health::Unknown)
        );
        assert_eq!(
            (s[1].url.as_str(), s[1].health),
            ("http://a", Health::Error)
        );
        assert_eq!(s[1].error.as_deref(), Some("cannot connect"));
    }
}
