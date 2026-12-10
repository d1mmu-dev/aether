use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use aether_core::auth::JwtKeys;
use aether_core::cipher::Cipher;
use aether_core::events::EventBus;
use aether_core::identify::IdentifySwitch;
use aether_db::PgPool;
use aether_db::settings_kv::SettingsCache;
use aether_ident::AnalysisRuntimeCache;
use aether_ident::IdentCtx;
use aether_ident::events::ProgressEvents;
use aether_library::scan::LibraryRoot;
use aether_library::transcode::Transcoder;
use aether_library::watch::{IgnoreSet, SharedStatus, WatchStatus};
use aether_net::Net;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::events::SseRegistry;
use crate::login_limit::LoginLimiter;

/// Library machinery the HTTP side shares with background tasks. Grows with later tasks (a
/// transcoder in Task 13, the organizer's use of the ignore set in Task 17).
#[derive(Clone, Default)]
pub struct LibraryServices {
    /// Written by the watcher, read by `GET /api/library/watch-status`.
    pub watch_status: SharedStatus,
    /// Paths the watcher must not react to (the organizer's own moves).
    pub ignore: IgnoreSet,
    /// The safety-net reconcile schedule (`AETHER_LIBRARY_SYNC_CRON`); `None` when off.
    pub sync_cron: Option<aether_jobs::schedule::Cron>,
}

impl LibraryServices {
    pub fn with_sync_cron(mut self, cron: Option<aether_jobs::schedule::Cron>) -> Self {
        self.sync_cron = cron;
        self
    }

    pub fn new(mode: aether_core::config::WatchMode) -> Self {
        Self {
            watch_status: Arc::new(std::sync::RwLock::new(WatchStatus::new(mode))),
            ignore: IgnoreSet::new(),
            sync_cron: None,
        }
    }
}

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    /// What kids profiles may not see, cached (`crate::kids`).
    pub kids: crate::kids::KidsCache,
    pub jwt: Arc<JwtKeys>,
    pub events: EventBus,
    pub sse: Arc<SseRegistry>,
    /// Cancelled when the process is shutting down; long-lived responses (SSE) end on it.
    pub shutdown: CancellationToken,
    /// Bounds concurrent argon2 hash/verify work to the number of CPUs.
    pub password_work: Arc<Semaphore>,
    /// Where aether keeps its own files (artwork cache, ...). `None` disables features that need it.
    pub data_dir: Option<PathBuf>,
    /// `AETHER_ARTWORK_CACHE_MB` in bytes: the cover-art cache is trimmed to this after each write.
    pub artwork_cache_bytes: u64,
    /// The music library root that track paths are relative to. `None` until configured.
    /// Shared with the job worker and the watcher, so switching it reaches all of them.
    pub library_root: Option<LibraryRoot>,
    /// `AETHER_ORGANIZE_TARGET`: where the organizer's copy mode writes. `None` disables copy mode.
    pub organize_target: Option<PathBuf>,
    pub library: LibraryServices,
    /// `AETHER_PUBLIC_URL`, shown to clients by `GET /api/system-settings/public-config`.
    pub public_url: Option<String>,
    /// Cached mp3 transcodes for the stream endpoint. `None` serves every stream as the original.
    pub transcoder: Option<Transcoder>,
    /// Encrypts secrets stored in the database. Random per process unless `with_cipher` is used.
    pub cipher: Arc<Cipher>,
    /// The key-value settings (`settings_kv`), cached for a minute; a POST replaces the entry.
    pub settings: SettingsCache,
    /// Whether outbound lookups may run: `autoEnrichMetadata` and `AETHER_IDENTIFY` (D-111).
    pub identify: IdentifySwitch,
    /// The one outbound HTTP client (spec §7). `Net::disabled()` unless `with_net` is used.
    pub net: Arc<Net>,
    /// slskd search sessions and bounds (M7, D-292); in memory only.
    pub soulseek: crate::soulseek::SlskdSearches,
    /// The process registered the `slskd_download` worker (an explicit completed directory was
    /// configured). Without it the download routes refuse and `canAcquire` stays false.
    pub slskd_downloads: bool,
    /// The Aether-managed local slskd whose Soulseek account may be edited (D-307); `None`: every
    /// configured instance is external and its account is read-only here.
    pub slskd_managed: Option<aether_core::config::SlskdManaged>,
    /// How long a managed account save waits for slskd to reload its file (tests shorten it).
    pub account_readback: Duration,
    pub podcast_catalog: aether_podcast::catalog::Catalog,
    /// `PREVIEW_RSS_TIMEOUT_MS` (Task 14): how long a podcast preview's feed read may take.
    /// Tests shrink it so a feed host that never answers does not stall the suite.
    pub preview_feed_timeout: Duration,
    /// Whether fingerprints can be made: ffmpeg was found at startup and `ACOUSTID_DISABLED`
    /// is not set (spec §9.4). `GET /api/system/features` answers it as `fpcalc`.
    pub fpcalc: bool,
    /// `FANART_API_KEY`, for enrichment when no enabled key is stored (spec §15.1). A secret:
    /// `AppState` has no `Debug`, and nothing logs or returns it.
    pub fanart_env_key: Option<String>,
    /// The identification machinery the process runs, for the enrichment controls. `None` in
    /// tests, where [`AppState::ident_ctx`] builds one from the other fields.
    pub ident: Option<IdentCtx>,
    /// `enrichment:progress` on [`Self::events`] (spec §17): the control routes announce their
    /// change here. The process's [`IdentCtx`] takes a clone, so the coordinator and the
    /// routes share one once-a-second window.
    pub progress_events: ProgressEvents,
    /// `GET /api/enrichment/progress`, kept for 5 s (upstream memoises it); a control that
    /// changes the counts drops it.
    pub progress_memo: Arc<Mutex<Option<(Instant, serde_json::Value)>>>,
    /// Failed password sign-ins, per (client IP, username).
    pub login_limit: Arc<LoginLimiter>,
    /// Limits app-token `last_used_at` writes to one a minute per token, on `/api` and `/rest`.
    pub app_token_touch: Arc<crate::throttle::Throttle>,
    /// The authenticated library-global map's compressed response (one content version).
    pub vibe_map_cache: Arc<crate::vibe_cache::VibeMapCache>,
    /// Verified native text inference in production; injectable for synthetic tests only.
    pub vibe_text_embedder: Arc<dyn aether_ident::stages::embedding::TextEmbedder>,
    /// The mixes' and radio's listener state (M5b, D-260): what upstream keeps in Redis, per profile, in process.
    pub listeners: Arc<aether_mixes::store::ListenerStore>,
    /// The release window's catalog (M5b Task 15): aether's own, empty at the start (owner Q3 = B, D-267);
    /// tests inject releases with [`AppState::with_releases`].
    pub releases: Arc<[aether_api_types::releases::Release]>,
    /// The update check in flight (M5b Task 17, upstream `inFlight`): callers that arrive while it runs share it.
    pub update_check: Arc<crate::update_check::UpdateFlight>,
    /// The mood pages' song counts ([`crate::mood_counts`]).
    pub mood_counts: Arc<crate::mood_counts::MoodCounts>,
    /// Counts `password_permit()` calls, so tests can prove no argon2 work was started.
    password_permits: Arc<AtomicU64>,
    /// Callers waiting for a password permit now.
    password_waiting: Arc<std::sync::atomic::AtomicUsize>,
}

/// The most callers that wait for argon2 work at once (see [`AppState::password_permit`]).
pub const MAX_PASSWORD_WAITING: usize = 64;

/// Too many sign-ins are already waiting for password work: answered 429.
#[derive(Debug, thiserror::Error)]
#[error("too many sign-in attempts at once")]
pub struct PasswordQueueFull;

impl AppState {
    pub fn new(pool: PgPool, session_secret: &str) -> Self {
        Self::with_shutdown(pool, session_secret, CancellationToken::new())
    }

    pub fn with_shutdown(pool: PgPool, session_secret: &str, shutdown: CancellationToken) -> Self {
        let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
        let cipher = Arc::new(Cipher::random());
        let events = EventBus::new(1024);
        let net = Arc::new(Net::disabled());
        let podcast_catalog = aether_podcast::catalog::Catalog::new(net.clone(), pool.clone());
        Self {
            kids: Default::default(),
            podcast_catalog,
            preview_feed_timeout: aether_podcast::preview::PREVIEW_RSS_TIMEOUT,
            settings: SettingsCache::new(pool.clone(), cipher.clone()),
            identify: IdentifySwitch::new(false, true),
            net,
            soulseek: crate::soulseek::SlskdSearches::default(),
            slskd_downloads: false,
            slskd_managed: None,
            account_readback: Duration::from_secs(5),
            pool,
            jwt: Arc::new(JwtKeys::new(session_secret)),
            progress_events: ProgressEvents::new(events.clone()),
            events,
            sse: Arc::new(SseRegistry::new()),
            shutdown,
            password_work: Arc::new(Semaphore::new(cpus.max(1))),
            data_dir: None,
            artwork_cache_bytes: 512 * 1024 * 1024,
            library_root: None,
            organize_target: None,
            library: LibraryServices::default(),
            public_url: None,
            transcoder: None,
            cipher,
            fpcalc: false,
            fanart_env_key: None,
            ident: None,
            progress_memo: Arc::new(Mutex::new(None)),
            login_limit: Arc::new(LoginLimiter::new()),
            app_token_touch: Arc::new(crate::throttle::Throttle::new(
                crate::throttle::TOUCH_INTERVAL,
            )),
            vibe_map_cache: Arc::default(),
            vibe_text_embedder: Arc::new(aether_ident::stages::embedding::NativeTextEmbedder),
            listeners: Arc::default(),
            releases: aether_mixes::catalog::releases().into(),
            update_check: Arc::default(),
            mood_counts: Arc::default(),
            password_permits: Arc::new(AtomicU64::new(0)),
            password_waiting: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
        }
    }

    /// Records that an app token was used, at most once a minute, without making the request
    /// wait.
    pub fn app_token_used(&self, key_id: uuid::Uuid, now: std::time::Instant) {
        if self.app_token_touch.allow(key_id, now) {
            let pool = self.pool.clone();
            tokio::spawn(async move {
                if let Err(error) = aether_db::api_keys::touch(&pool, key_id).await {
                    tracing::warn!(key_id = %key_id, ?error, "cannot record app token use");
                }
            });
        }
    }

    pub fn with_cipher(mut self, cipher: Cipher) -> Self {
        self.cipher = Arc::new(cipher);
        self.settings = SettingsCache::new(self.pool.clone(), self.cipher.clone());
        self
    }

    pub fn with_settings(mut self, settings: SettingsCache) -> Self {
        self.settings = settings;
        self
    }

    pub fn with_identify(mut self, identify: IdentifySwitch) -> Self {
        self.identify = identify;
        self
    }

    pub fn with_net(mut self, net: Arc<Net>) -> Self {
        self.podcast_catalog =
            aether_podcast::catalog::Catalog::new(net.clone(), self.pool.clone());
        self.net = net;
        self
    }

    /// Marks that this process registered the `slskd_download` worker (see `slskd_downloads`).
    pub fn with_slskd_downloads(mut self, registered: bool) -> Self {
        self.slskd_downloads = registered;
        self
    }

    /// Names the managed local slskd (deployment configuration only, D-307).
    pub fn with_slskd_managed(
        mut self,
        managed: Option<aether_core::config::SlskdManaged>,
    ) -> Self {
        self.slskd_managed = managed;
        self
    }

    /// Overrides [`AppState::account_readback`] (tests).
    pub fn with_account_readback(mut self, wait: Duration) -> Self {
        self.account_readback = wait;
        self
    }

    /// Overrides the slskd search bounds (tests: short deadlines).
    pub fn with_slskd_search_limits(mut self, limits: aether_net::slskd::SearchLimits) -> Self {
        self.soulseek = crate::soulseek::SlskdSearches::new(limits);
        self
    }

    /// Overrides [`AppState::preview_feed_timeout`] (tests: a feed host that never answers).
    pub fn with_preview_feed_timeout(mut self, d: Duration) -> Self {
        self.preview_feed_timeout = d;
        self
    }

    pub fn with_fpcalc(mut self, fpcalc: bool) -> Self {
        self.fpcalc = fpcalc;
        self
    }

    pub fn with_fanart_env_key(mut self, key: Option<String>) -> Self {
        self.fanart_env_key = key;
        self
    }

    /// A release catalog in place of aether's own (tests).
    pub fn with_releases(mut self, releases: Vec<aether_api_types::releases::Release>) -> Self {
        self.releases = releases.into();
        self
    }

    /// The process's identification context, so the enrichment controls act with its config.
    pub fn with_ident(mut self, ident: IdentCtx) -> Self {
        self.ident = Some(ident);
        self
    }

    /// The identification context: the one the process runs, else one built from this state.
    pub fn ident_ctx(&self) -> IdentCtx {
        if let Some(ctx) = &self.ident {
            return ctx.clone();
        }
        let data_dir = self.data_dir.clone().unwrap_or_default();
        IdentCtx {
            pool: self.pool.clone(),
            net: self.net.clone(),
            cipher: self.cipher.clone(),
            events: self.events.clone(),
            library: aether_library::scan::LibraryCtx {
                pool: self.pool.clone(),
                root: self
                    .library_root
                    .clone()
                    .unwrap_or_else(|| LibraryRoot::new(PathBuf::new())),
                events: self.events.clone(),
                data_dir,
                ignore: self.library.ignore.clone(),
            },
            settings: self.settings.clone(),
            config: aether_ident::IdentConfig {
                fingerprinting: self.fpcalc,
                fingerprint_workers: 1,
                acoustid_disabled: false,
                acoustid_env_key: None,
                fanart_env_key: self.fanart_env_key.clone(),
                artist_timeout: aether_ident::artist::ARTIST_TIMEOUT,
                embedding: aether_ident::EmbeddingConfig::default(),
                analysis: aether_ident::AnalysisConfig::default(),
                vibe: aether_ident::VibeConfig::default(),
            },
            last_cycle: Default::default(),
            progress_events: self.progress_events.clone(),
            embedding_runtime: Default::default(),
            analysis_runtime: AnalysisRuntimeCache::default(),
            acoustid_hold: Default::default(),
        }
    }

    /// Drops the memoised progress answer.
    pub fn invalidate_progress(&self) {
        *self.progress_memo.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn with_public_url(mut self, public_url: Option<String>) -> Self {
        self.public_url = public_url;
        self
    }

    pub fn with_artwork_cache_mb(mut self, mb: u64) -> Self {
        self.artwork_cache_bytes = mb.saturating_mul(1024 * 1024);
        self
    }

    pub fn with_data_dir(mut self, data_dir: PathBuf) -> Self {
        self.data_dir = Some(data_dir);
        self
    }

    pub fn with_library_root(mut self, root: PathBuf) -> Self {
        self.library_root = Some(LibraryRoot::new(root));
        self
    }

    /// Uses `root` itself, so a switch made elsewhere (the organizer job) shows here.
    pub fn with_shared_library_root(mut self, root: LibraryRoot) -> Self {
        self.library_root = Some(root);
        self
    }

    /// The current library root.
    pub fn library_root(&self) -> Option<PathBuf> {
        self.library_root.as_ref().map(LibraryRoot::get)
    }

    pub fn with_organize_target(mut self, target: Option<PathBuf>) -> Self {
        self.organize_target = target;
        self
    }

    pub fn with_transcoder(mut self, transcoder: Transcoder) -> Self {
        self.transcoder = Some(transcoder);
        self
    }

    pub fn with_library_services(mut self, services: LibraryServices) -> Self {
        self.library = services;
        self
    }

    /// One argon2 hash or verify on the blocking pool, under [`Self::password_permit`].
    pub async fn argon2<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> anyhow::Result<T> {
        with_permit(self.password_permit().await?, work).await
    }

    /// A permit for one argon2 hash or verify. At most [`MAX_PASSWORD_WAITING`] callers wait
    /// for one; any more are refused at once with [`PasswordQueueFull`] (a 429), so a flood of
    /// sign-in attempts under fresh names cannot queue unbounded CPU work (audit A-4). Move the
    /// permit into the blocking work ([`with_permit`]): held by the handler, it would be freed
    /// when a client hangs up while the work keeps running.
    pub async fn password_permit(&self) -> anyhow::Result<OwnedSemaphorePermit> {
        self.password_permits.fetch_add(1, Ordering::Relaxed);
        if let Ok(permit) = self.password_work.clone().try_acquire_owned() {
            return Ok(permit);
        }
        if self.password_waiting.fetch_add(1, Ordering::AcqRel) >= MAX_PASSWORD_WAITING {
            self.password_waiting.fetch_sub(1, Ordering::AcqRel);
            return Err(PasswordQueueFull.into());
        }
        let permit = self.password_work.clone().acquire_owned().await;
        self.password_waiting.fetch_sub(1, Ordering::AcqRel);
        Ok(permit?)
    }

    /// How many password permits have been requested so far.
    pub fn password_permits_issued(&self) -> u64 {
        self.password_permits.load(Ordering::Relaxed)
    }
}

/// Runs `work` on the blocking pool and frees `permit` when the work ends, not when the
/// caller is dropped: a client that hangs up must not free a slot whose work still runs.
pub async fn with_permit<T: Send + 'static>(
    permit: OwnedSemaphorePermit,
    work: impl FnOnce() -> T + Send + 'static,
) -> anyhow::Result<T> {
    Ok(tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Audit quality A-1: a slot stays taken while its blocking work runs, even when the caller
    /// (a request whose client hung up) is dropped.
    #[tokio::test]
    async fn a_dropped_caller_keeps_the_slot_until_the_work_ends() {
        let slots = Arc::new(Semaphore::new(1));
        let permit = slots.clone().acquire_owned().await.unwrap();
        let (release, wait) = std::sync::mpsc::channel::<()>();
        let (ended, done) = tokio::sync::oneshot::channel();
        let caller = tokio::spawn(with_permit(permit, move || {
            wait.recv().ok();
            ended.send(()).ok();
        }));
        tokio::time::sleep(Duration::from_millis(50)).await;
        caller.abort();
        let _ = caller.await;
        assert_eq!(
            slots.available_permits(),
            0,
            "freed while the work still runs"
        );
        release.send(()).unwrap();
        done.await.unwrap();
        drop(
            tokio::time::timeout(Duration::from_secs(5), slots.acquire())
                .await
                .expect("freed once the work ended")
                .unwrap(),
        );
    }
}
