//! Soulseek search and downloads through the server's slskd (M7 Task 5b, D-304).
//!
//! The server is authoritative: it validates every file name and destination again, and a
//! request is only ever *asked* to cancel. Everything here builds exactly what is sent (no silent
//! trimming or renaming) and reads the state-only answers. Peer names and paths are untrusted text
//! and are only shown as text.

use super::client::{ApiClient, ApiError};
use super::soulseek_network::Network;
use crate::i18n::Msg;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PUBLIC_CONFIG_PATH: &str = "/api/system-settings/public-config";
pub const SEARCH_PATH: &str = "/api/soulseek/search";
pub const DOWNLOADS_PATH: &str = "/api/soulseek/downloads";
pub const ALBUMS_PATH: &str = "/api/soulseek/albums";

/// The server's search text limit (characters).
pub const MAX_QUERY_CHARS: usize = 200;
/// The server's per-file size limit.
pub const MAX_FILE_BYTES: u64 = 1 << 30;
/// Longest path component the server accepts (bytes).
const NAME_MAX: usize = 255;
/// The prefix the library reserves for its own part files.
const RESERVED_PREFIX: &str = ".aether-ingest-";
/// Requests the page lists.
pub const RECENT_LIMIT: u32 = 50;

/// `canAcquireSoulseek`: the server's narrow capability for this page. The general `canAcquire`
/// is deliberately not read (it stays false; D-304).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct Capability {
    #[serde(rename = "canAcquireSoulseek", default)]
    pub soulseek: bool,
}

/// One search result row (the server's upstream-shaped `formatSearchResult`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub username: String,
    /// The peer's full path: what a download request names as `filename`.
    pub path: String,
    pub filename: String,
    pub size: u64,
    #[serde(default)]
    pub bitrate: u64,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub parsed_artist: Option<String>,
    #[serde(default)]
    pub parsed_album: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Results {
    pub results: Vec<Hit>,
    pub complete: bool,
}

#[derive(Deserialize)]
struct Started {
    #[serde(rename = "searchId")]
    search_id: String,
}

/// A download request as its owner sees it (state only).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: String,
    pub state: String,
    #[serde(default)]
    pub cancel_requested: bool,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub reconcile_reason: Option<String>,
    pub expected_size: u64,
    pub destination: String,
    #[serde(default)]
    pub receipt_bytes: Option<u64>,
}

#[derive(Deserialize)]
struct Downloads {
    downloads: Vec<Download>,
}

#[derive(Deserialize)]
struct Created {
    id: String,
}

#[derive(Deserialize)]
struct CancelAnswer {
    state: String,
}

/// The two views of the profile's recent download requests.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DownloadTab {
    #[default]
    Active,
    History,
}

impl DownloadTab {
    pub fn includes(self, state: &str) -> bool {
        match self {
            Self::Active => phase(state) != Phase::Finished,
            Self::History => phase(state) == Phase::Finished,
        }
    }
}

/// What a cancel answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cancelled {
    /// Cancelled at once (nothing had been sent to slskd).
    Done,
    /// Asked; the worker stops it if it still can.
    Requested,
}

/// The exact enqueue body (`username, filename, size, artist, album`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NewDownload {
    pub username: String,
    pub filename: String,
    pub size: u64,
    pub artist: String,
    pub album: String,
}

/// A query as sent: trimmed, non-empty, within the server's limit.
/// Where an album grab is (`GET /api/soulseek/albums/{id}`, D-401).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum Grab {
    Searching,
    /// `done`/`failed`/`pending`: the followed downloads, counted when asked.
    Queued {
        files: u32,
        skipped: u32,
        #[serde(default)]
        done: u32,
        #[serde(default)]
        failed: u32,
        #[serde(default)]
        pending: u32,
    },
    NotFound,
    Failed,
}

#[derive(Deserialize)]
struct GrabStarted {
    id: String,
}

/// The quality a grab asks for (D-404); the server's `quality` names.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GrabQuality {
    /// Lossless when found, else the best lossy.
    #[default]
    Best,
    Lossless,
    Mp3,
}

impl GrabQuality {
    pub const ALL: [GrabQuality; 3] = [GrabQuality::Best, GrabQuality::Lossless, GrabQuality::Mp3];

    pub fn name(self) -> &'static str {
        match self {
            GrabQuality::Best => "best",
            GrabQuality::Lossless => "lossless",
            GrabQuality::Mp3 => "mp3",
        }
    }

    /// An unknown name is [`GrabQuality::Best`].
    pub fn parse(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|q| q.name() == name)
            .unwrap_or_default()
    }
}

/// What one grab asks for: an album, or one song of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrabRequest {
    pub artist: String,
    pub album: String,
    pub track: Option<String>,
}

pub fn grab_body(request: &GrabRequest, quality: GrabQuality) -> Value {
    let mut body =
        json!({ "artist": request.artist, "album": request.album, "quality": quality.name() });
    if let Some(track) = &request.track {
        body["track"] = json!(track);
    }
    body
}

/// Asks the server to find and queue an album or a song; answers the grab's id.
pub async fn grab(
    client: &ApiClient,
    request: &GrabRequest,
    quality: GrabQuality,
) -> Result<String, ApiError> {
    let started: GrabStarted = client
        .post(ALBUMS_PATH, &grab_body(request, quality))
        .await?;
    Ok(started.id)
}

pub async fn grab_status(client: &ApiClient, id: &str) -> Result<Grab, ApiError> {
    client.get(&format!("{ALBUMS_PATH}/{id}")).await
}

pub fn search_body(typed: &str) -> Result<Value, Msg> {
    let query = typed.trim();
    if query.is_empty() {
        return Err(Msg::SoulseekQueryRequired);
    }
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(Msg::SoulseekQueryTooLong);
    }
    Ok(json!({ "query": query }))
}

/// One destination folder name, checked as typed (the server's rules, plus no surrounding spaces).
pub fn check_component(name: &str) -> Result<(), Msg> {
    if name.trim().is_empty() {
        return Err(Msg::SoulseekNameRequired);
    }
    if name.trim() != name {
        return Err(Msg::SoulseekNameSpaces);
    }
    if name.len() > NAME_MAX {
        return Err(Msg::SoulseekNameTooLong);
    }
    let b = name.as_bytes();
    if name == "."
        || name == ".."
        || name.starts_with(RESERVED_PREFIX)
        || name
            .chars()
            .any(|c| c == '/' || c == '\\' || c.is_control())
        || (b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':')
    {
        return Err(Msg::SoulseekNameInvalid);
    }
    Ok(())
}

/// The remote path's last component: the local file name the server will use.
pub fn leaf(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or_default()
}

/// A peer's folder name offered as a suggestion only when it is already valid; never repaired.
pub fn suggestion(parsed: Option<&str>) -> String {
    parsed
        .filter(|name| check_component(name).is_ok())
        .unwrap_or_default()
        .to_owned()
}

/// The request for `hit` into `<artist>/<album>/<file>`, or why it cannot be sent.
pub fn download_body(hit: &Hit, artist: &str, album: &str) -> Result<NewDownload, Msg> {
    if hit.size == 0 {
        return Err(Msg::SoulseekEmptyFile);
    }
    if hit.size > MAX_FILE_BYTES {
        return Err(Msg::SoulseekFileTooLarge);
    }
    if check_component(leaf(&hit.path)).is_err() {
        return Err(Msg::SoulseekRemoteNameInvalid);
    }
    check_component(artist)?;
    check_component(album)?;
    Ok(NewDownload {
        username: hit.username.clone(),
        filename: hit.path.clone(),
        size: hit.size,
        artist: artist.to_owned(),
        album: album.to_owned(),
    })
}

/// `<artist>/<album>/<file>` as it will appear under the library folder.
pub fn destination(hit: &Hit, artist: &str, album: &str) -> String {
    format!("{artist}/{album}/{}", leaf(&hit.path))
}

/// The states the server reports, with what the page may offer for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Still moving: the list keeps following it.
    Active,
    /// Stopped and waiting for a person to settle it (never retried by itself).
    NeedsPerson,
    /// Finished for good.
    Finished,
}

pub fn phase(state: &str) -> Phase {
    match state {
        "published" | "failed" | "cancelled" => Phase::Finished,
        "needs_reconcile" => Phase::NeedsPerson,
        // Includes `published_not_durable` and any state this page does not know yet.
        _ => Phase::Active,
    }
}

/// Whether a cancel may still be asked for (the server's cancellable states, not yet asked).
pub fn cancellable(d: &Download) -> bool {
    !d.cancel_requested
        && matches!(
            d.state.as_str(),
            "requested" | "enqueue_sent" | "remote_active" | "remote_succeeded" | "publishing"
        )
}

/// The label of a known state; `None` for one this page does not know (shown as received).
pub fn state_label(state: &str) -> Option<Msg> {
    Some(match state {
        "requested" => Msg::DlStateRequested,
        "enqueue_sent" => Msg::DlStateEnqueueSent,
        "remote_active" => Msg::DlStateRemoteActive,
        "remote_succeeded" => Msg::DlStateRemoteSucceeded,
        "publishing" => Msg::DlStatePublishing,
        "published" => Msg::DlStatePublished,
        "published_not_durable" => Msg::DlStatePublishedNotDurable,
        "failed" => Msg::DlStateFailed,
        "cancelled" => Msg::DlStateCancelled,
        "needs_reconcile" => Msg::DlStateNeedsReconcile,
        _ => return None,
    })
}

/// The text of a known failure code; `None` for an unknown one (shown as received).
pub fn failure_label(code: &str) -> Option<Msg> {
    Some(match code {
        "remote_rejected" => Msg::DlFailRemoteRejected,
        "remote_failed" => Msg::DlFailRemoteFailed,
        "timed_out" => Msg::DlFailTimedOut,
        "source_missing" => Msg::DlFailSourceMissing,
        "destination_exists" => Msg::DlFailDestinationExists,
        "ingest_failed" => Msg::DlFailIngestFailed,
        "settings_changed" => Msg::DlFailSettingsChanged,
        "manual" => Msg::DlFailManual,
        _ => return None,
    })
}

/// What a failed enqueue means for the person: no answer at all leaves the outcome unknown (the
/// request may have been stored), so the page re-reads the list and never repeats the POST itself.
pub fn enqueue_failure(err: &ApiError) -> Result<String, Msg> {
    match err.status {
        None => Err(Msg::SoulseekEnqueueUnknown),
        Some(_) => Ok(err.message.clone()),
    }
}

pub fn search_path(id: &str) -> String {
    format!("{SEARCH_PATH}/{id}")
}

pub fn download_path(id: &str) -> String {
    format!("{DOWNLOADS_PATH}/{id}")
}

/// Server ids are UUIDs; anything else is never put into a path.
pub fn is_id(s: &str) -> bool {
    s.len() == 36 && s.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn bad_id() -> ApiError {
    ApiError {
        status: None,
        message: "invalid id in the server's answer".into(),
    }
}

pub async fn capability(client: &ApiClient) -> Result<Capability, ApiError> {
    client.get(PUBLIC_CONFIG_PATH).await
}

/// Whether the page can offer search (D-306).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    /// Downloads are set up and slskd is connected and signed in.
    Ready,
    /// The server does not offer Soulseek downloads (no network status is read).
    Unavailable,
    /// Set up, but slskd is not signed in to the network (or did not answer).
    Offline(Network),
}

/// The readiness for a capability and, when it is on, the network status read for it.
pub fn readiness_of(capability: Capability, network: Option<Network>) -> Readiness {
    match network {
        _ if !capability.soulseek => Readiness::Unavailable,
        Some(n) if n.search_ready => Readiness::Ready,
        Some(n) => Readiness::Offline(n),
        None => Readiness::Unavailable,
    }
}

/// The capability first; the network status only when the capability is on.
pub async fn readiness(client: &ApiClient) -> Result<Readiness, ApiError> {
    let capability = capability(client).await?;
    let network = if capability.soulseek {
        Some(super::soulseek_network::status(client).await?)
    } else {
        None
    };
    Ok(readiness_of(capability, network))
}

/// Starts a search; the answer is its id.
pub async fn start(client: &ApiClient, body: &Value) -> Result<String, ApiError> {
    let started: Started = client.post(SEARCH_PATH, body).await?;
    if is_id(&started.search_id) {
        Ok(started.search_id)
    } else {
        Err(bad_id())
    }
}

pub async fn results(client: &ApiClient, id: &str) -> Result<Results, ApiError> {
    client.get(&search_path(id)).await
}

/// Discards a search the page no longer shows (best effort; it also expires on its own).
pub async fn discard(client: &ApiClient, id: &str) -> Result<(), ApiError> {
    client.delete::<Value>(&search_path(id)).await.map(|_| ())
}

pub async fn enqueue(client: &ApiClient, body: &NewDownload) -> Result<String, ApiError> {
    let created: Created = client.post(DOWNLOADS_PATH, body).await?;
    Ok(created.id)
}

pub async fn recent(client: &ApiClient) -> Result<Vec<Download>, ApiError> {
    let list: Downloads = client
        .get(&format!("{DOWNLOADS_PATH}?limit={RECENT_LIMIT}"))
        .await?;
    Ok(list.downloads)
}

pub async fn cancel(client: &ApiClient, id: &str) -> Result<Cancelled, ApiError> {
    let answer: CancelAnswer = client.delete(&download_path(id)).await?;
    Ok(if answer.state == "cancelled" {
        Cancelled::Done
    } else {
        Cancelled::Requested
    })
}

/// Settles a request waiting for a person as `failed` or `cancelled` (never as published).
pub async fn reconcile(client: &ApiClient, id: &str, cancelled: bool) -> Result<(), ApiError> {
    let resolution = if cancelled { "cancelled" } else { "failed" };
    client
        .post::<_, Value>(
            &format!("{}/reconcile", download_path(id)),
            &json!({ "resolution": resolution }),
        )
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_grab_body_names_the_quality_and_the_optional_track() {
        use super::{GrabQuality, GrabRequest, grab_body};
        let mut r = GrabRequest {
            artist: "Daft Punk".into(),
            album: "RAM".into(),
            track: None,
        };
        assert_eq!(
            grab_body(&r, GrabQuality::default()),
            serde_json::json!({"artist": "Daft Punk", "album": "RAM", "quality": "best"})
        );
        r.track = Some("Get Lucky".into());
        assert_eq!(grab_body(&r, GrabQuality::Mp3)["track"], "Get Lucky");
        assert_eq!(grab_body(&r, GrabQuality::Mp3)["quality"], "mp3");
        assert_eq!(GrabQuality::parse("lossless"), GrabQuality::Lossless);
        assert_eq!(GrabQuality::parse("??"), GrabQuality::Best);
    }

    #[test]
    fn grab_states_decode() {
        use super::Grab;
        let g = |v: serde_json::Value| serde_json::from_value::<Grab>(v).unwrap();
        assert_eq!(
            g(serde_json::json!({"state": "searching"})),
            Grab::Searching
        );
        assert_eq!(
            g(
                serde_json::json!({"state": "queued", "files": 9, "skipped": 1, "done": 2, "failed": 1, "pending": 7})
            ),
            Grab::Queued {
                files: 9,
                skipped: 1,
                done: 2,
                failed: 1,
                pending: 7,
            }
        );
        assert_eq!(g(serde_json::json!({"state": "notFound"})), Grab::NotFound);
    }

    use super::*;

    #[test]
    fn history_contains_only_terminal_states_and_keeps_uncertain_work_active() {
        for state in ["published", "failed", "cancelled"] {
            assert!(DownloadTab::History.includes(state));
            assert!(!DownloadTab::Active.includes(state));
        }
        for state in [
            "requested",
            "enqueue_sent",
            "remote_active",
            "remote_succeeded",
            "publishing",
            "published_not_durable",
            "needs_reconcile",
            "future_state",
        ] {
            assert!(DownloadTab::Active.includes(state));
            assert!(!DownloadTab::History.includes(state));
        }
    }

    fn hit(path: &str, size: u64) -> Hit {
        Hit {
            username: "peer-a".into(),
            path: path.into(),
            filename: leaf(path).into(),
            size,
            bitrate: 0,
            format: "flac".into(),
            parsed_artist: Some("Artist".into()),
            parsed_album: Some("Album".into()),
        }
    }

    #[test]
    fn search_results_decode_from_the_server_wire() {
        let r: Results = serde_json::from_value(json!({
            "results": [{
                "username": "peer-a", "path": "Music\\Artist\\Album\\01 - Song.flac",
                "filename": "01 - Song.flac", "size": 30000000, "bitrate": 1000, "format": "flac",
                "parsedArtist": "Artist", "parsedAlbum": "Album", "parsedTitle": "Song"
            }, {
                "username": "peer-b", "path": "b/x.mp3", "filename": "x.mp3", "size": 0,
                "bitrate": 0, "format": "mp3", "parsedAlbum": "b", "parsedTitle": "x"
            }],
            "count": 2, "complete": true
        }))
        .unwrap();
        assert!(r.complete);
        assert_eq!(r.results[0].parsed_artist.as_deref(), Some("Artist"));
        assert_eq!(r.results[1].parsed_artist, None);
        assert_eq!(r.results[1].path, "b/x.mp3");
    }

    #[test]
    fn download_status_and_list_decode_from_the_server_wire() {
        let d: Download = serde_json::from_value(json!({
            "id": "01a211c3-4d82-7068-b5bd-01518f7fa755", "state": "needs_reconcile",
            "cancelRequested": false, "failureReason": null, "reconcileReason": "remote_unknown",
            "expectedSize": 30000, "destination": "Artist/Album/01 - Song.flac", "receiptBytes": null
        }))
        .unwrap();
        assert_eq!(d.reconcile_reason.as_deref(), Some("remote_unknown"));
        assert_eq!(phase(&d.state), Phase::NeedsPerson);
        let list: Downloads = serde_json::from_value(json!({ "downloads": [] })).unwrap();
        assert!(list.downloads.is_empty());
        let cap: Capability = serde_json::from_value(
            json!({"publicUrl": "", "canAcquire": false, "canAcquireSoulseek": true}),
        )
        .unwrap();
        assert!(cap.soulseek);
        // An older server without the narrow flag: off, and the general flag is never used.
        let old: Capability =
            serde_json::from_value(json!({"publicUrl": "", "canAcquire": true})).unwrap();
        assert!(!old.soulseek);
    }

    #[test]
    fn the_enqueue_body_is_exactly_the_five_fields_as_chosen() {
        let h = hit("Music\\Artist\\Album\\01 - Song.flac", 30000);
        let body = download_body(&h, "Some Artist", "Some Album").unwrap();
        assert_eq!(
            serde_json::to_value(&body).unwrap(),
            json!({
                "username": "peer-a", "filename": "Music\\Artist\\Album\\01 - Song.flac",
                "size": 30000, "artist": "Some Artist", "album": "Some Album"
            })
        );
        assert_eq!(
            destination(&h, "Some Artist", "Some Album"),
            "Some Artist/Some Album/01 - Song.flac"
        );
    }

    #[test]
    fn destination_names_are_checked_as_typed_never_repaired() {
        let h = hit("a/b/c.flac", 1);
        for (artist, why) in [
            ("", Msg::SoulseekNameRequired),
            ("   ", Msg::SoulseekNameRequired),
            (" AC", Msg::SoulseekNameSpaces),
            ("AC ", Msg::SoulseekNameSpaces),
            ("AC/DC", Msg::SoulseekNameInvalid),
            ("AC\\DC", Msg::SoulseekNameInvalid),
            ("..", Msg::SoulseekNameInvalid),
            (".", Msg::SoulseekNameInvalid),
            ("C:x", Msg::SoulseekNameInvalid),
            ("a\u{7}b", Msg::SoulseekNameInvalid),
            (".aether-ingest-x", Msg::SoulseekNameInvalid),
        ] {
            assert_eq!(download_body(&h, artist, "Album"), Err(why), "{artist:?}");
            assert_eq!(
                download_body(&h, "Artist", artist),
                Err(why),
                "album {artist:?}"
            );
        }
        let long = "ą".repeat(128); // 256 bytes
        assert_eq!(
            download_body(&h, &long, "Album"),
            Err(Msg::SoulseekNameTooLong)
        );
        assert!(download_body(&h, &"a".repeat(255), "Album").is_ok());
        assert!(download_body(&h, "Sigur Rós", "( )").is_ok());
    }

    #[test]
    fn files_the_server_would_refuse_are_not_offered() {
        assert_eq!(
            download_body(&hit("a/b/c.flac", 0), "A", "B"),
            Err(Msg::SoulseekEmptyFile)
        );
        assert_eq!(
            download_body(&hit("a/b/c.flac", MAX_FILE_BYTES + 1), "A", "B"),
            Err(Msg::SoulseekFileTooLarge)
        );
        assert!(download_body(&hit("a/b/c.flac", MAX_FILE_BYTES), "A", "B").is_ok());
        for path in ["a/b/", "a\\..", "a/.aether-ingest-1.part"] {
            assert_eq!(
                download_body(&hit(path, 5), "A", "B"),
                Err(Msg::SoulseekRemoteNameInvalid),
                "{path}"
            );
        }
    }

    #[test]
    fn suggestions_are_only_valid_peer_folder_names() {
        assert_eq!(suggestion(Some("Artist")), "Artist");
        assert_eq!(suggestion(Some("AC/DC")), "");
        assert_eq!(suggestion(Some(" padded ")), "");
        assert_eq!(suggestion(Some("..")), "");
        assert_eq!(suggestion(None), "");
    }

    #[test]
    fn search_text_is_trimmed_and_bounded() {
        assert_eq!(search_body("  a b "), Ok(json!({ "query": "a b" })));
        assert_eq!(search_body("   "), Err(Msg::SoulseekQueryRequired));
        assert!(search_body(&"ż".repeat(200)).is_ok());
        assert_eq!(
            search_body(&"ż".repeat(201)),
            Err(Msg::SoulseekQueryTooLong)
        );
    }

    #[test]
    fn only_server_cancellable_states_offer_cancel() {
        let mut d: Download = serde_json::from_value(json!({
            "id": "x", "state": "requested", "expectedSize": 1, "destination": "a/b/c"
        }))
        .unwrap();
        for (state, can, ph) in [
            ("requested", true, Phase::Active),
            ("enqueue_sent", true, Phase::Active),
            ("remote_active", true, Phase::Active),
            ("remote_succeeded", true, Phase::Active),
            ("publishing", true, Phase::Active),
            ("published_not_durable", false, Phase::Active),
            ("published", false, Phase::Finished),
            ("failed", false, Phase::Finished),
            ("cancelled", false, Phase::Finished),
            ("needs_reconcile", false, Phase::NeedsPerson),
            ("brand_new_state", false, Phase::Active),
        ] {
            d.state = state.into();
            assert_eq!(cancellable(&d), can, "{state}");
            assert_eq!(phase(state), ph, "{state}");
            assert_eq!(state_label(state).is_some(), state != "brand_new_state");
        }
        d.state = "remote_active".into();
        d.cancel_requested = true;
        assert!(!cancellable(&d), "already asked");
        assert_eq!(failure_label("timed_out"), Some(Msg::DlFailTimedOut));
        assert_eq!(failure_label("something_else"), None);
    }

    #[test]
    fn a_missing_answer_is_an_unknown_outcome_not_a_failure() {
        let network = ApiError {
            status: None,
            message: "NetworkError".into(),
        };
        assert_eq!(enqueue_failure(&network), Err(Msg::SoulseekEnqueueUnknown));
        let conflict = ApiError {
            status: Some(409),
            message: "Another download already holds this file or destination".into(),
        };
        assert_eq!(
            enqueue_failure(&conflict),
            Ok("Another download already holds this file or destination".into())
        );
    }

    #[test]
    fn ids_go_into_paths_only_when_they_are_uuids() {
        assert!(is_id("01a211c3-4d82-7068-b5bd-01518f7fa755"));
        for bad in [
            "",
            "../x",
            "01a211c3-4d82-7068-b5bd-01518f7fa75",
            "x".repeat(36).as_str(),
        ] {
            assert!(!is_id(bad), "{bad}");
        }
        assert_eq!(
            search_path("01a211c3-4d82-7068-b5bd-01518f7fa755"),
            "/api/soulseek/search/01a211c3-4d82-7068-b5bd-01518f7fa755"
        );
        assert_eq!(download_path("x"), "/api/soulseek/downloads/x");
    }

    #[test]
    fn search_is_offered_only_when_slskd_is_signed_in() {
        let on = Capability { soulseek: true };
        let off = Capability { soulseek: false };
        let net = |ready: bool, state: &str| Network {
            configured: true,
            reachable: true,
            state: Some(state.into()),
            search_ready: ready,
            ..Network::default()
        };
        assert_eq!(
            readiness_of(on, Some(net(true, "loggedIn"))),
            Readiness::Ready
        );
        for n in [
            net(false, "connected"),
            net(false, "disconnected"),
            Network::default(),
        ] {
            assert_eq!(readiness_of(on, Some(n.clone())), Readiness::Offline(n));
        }
        assert_eq!(
            readiness_of(off, Some(net(true, "loggedIn"))),
            Readiness::Unavailable
        );
        assert_eq!(readiness_of(off, None), Readiness::Unavailable);
    }
}
