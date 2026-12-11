//! `aether ml`: the remote machine-learning server (M12, D-395), Immich-style. It runs the CLAP
//! audio model, usually on a GPU machine, for hubs that list its URL in Settings. No database, no
//! library: it receives mel windows the hub computed, or whole files it decodes itself (CLAP and
//! the DSP readings), and answers ([`aether_ml::remote`]). With `AETHER_ML_API_KEY` set, only callers sending that key are served;
//! either way, bind it to a trusted network.

use std::net::SocketAddr;
use std::sync::Arc;

use aether_ml::clap::CLAP_EMBEDDING_DIM;
use aether_ml::onnx::{
    ActiveProvider, ClapAudioSession, ExecutionProvider, OnnxModel, ProviderConfig,
};
use aether_ml::remote::{self, Info, WINDOW_VALUES};
use anyhow::Context;
use axum::Router;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use tokio::sync::Semaphore;

/// The default port (Immich's ML server uses 3003; this one differs so both fit on one machine).
pub const DEFAULT_PORT: u16 = 3033;

/// One window in, one raw model output out.
pub trait AudioModel: Send + Sync + 'static {
    fn infer_window(&self, window: &[f32]) -> Result<[f32; CLAP_EMBEDDING_DIM], String>;
}

impl AudioModel for ClapAudioSession {
    fn infer_window(&self, window: &[f32]) -> Result<[f32; CLAP_EMBEDDING_DIM], String> {
        self.infer(window, 1)
            .map_err(|e| e.to_string())
            .map(|out| out[0])
    }
}

#[derive(Clone)]
pub struct MlServer {
    model: Arc<dyn AudioModel>,
    info: Arc<Info>,
    /// Requests inferring at once (the session pool's size).
    permits: Arc<Semaphore>,
    /// Whole files decoding at once (CPU: decode + loudness/key/tempo), apart from the
    /// inference slots so the model never waits for a decode.
    decoders: Arc<Semaphore>,
    /// Requests admitted at all, inferring or waiting: past it the server answers 503 at once,
    /// before reading a body, so a flood cannot queue unbounded memory (audit B-3).
    admitted: Arc<Semaphore>,
    /// Required in `Authorization: Bearer` when set.
    api_key: Option<Arc<str>>,
}

impl MlServer {
    pub fn new(model: Arc<dyn AudioModel>, info: Info, concurrent: usize) -> Self {
        Self {
            model,
            info: Arc::new(info),
            permits: Arc::new(Semaphore::new(concurrent.max(1))),
            decoders: Arc::new(Semaphore::new(concurrent.max(1))),
            admitted: Arc::new(Semaphore::new(concurrent.max(1) * QUEUE_PER_WORKER)),
            api_key: None,
        }
    }

    /// Decodes up to `decoders` files at once (at least one per inference slot). Admits two
    /// requests per decoder when that is more than the inference queue.
    pub fn with_decoders(mut self, decoders: usize) -> Self {
        let decoders = decoders.max(self.permits.available_permits());
        self.decoders = Arc::new(Semaphore::new(decoders));
        let admitted = (self.permits.available_permits() * QUEUE_PER_WORKER).max(decoders * 2);
        self.admitted = Arc::new(Semaphore::new(admitted));
        self
    }

    /// Serves only requests carrying `key` (checked with [`remote::check_api_key`] by the caller).
    pub fn with_api_key(mut self, key: Option<String>) -> Self {
        self.api_key = key.map(Into::into);
        self
    }

    /// `None` when the request may go on, else the 401 to answer.
    fn refuse(&self, headers: &HeaderMap) -> Option<Response> {
        use subtle::ConstantTimeEq;
        let key = self.api_key.as_deref()?;
        let given = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .unwrap_or("");
        if bool::from(given.as_bytes().ct_eq(key.as_bytes())) {
            return None;
        }
        Some(
            (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, "Bearer")],
                "missing or wrong API key",
            )
                .into_response(),
        )
    }
}

/// Waiting requests allowed per inference slot.
const QUEUE_PER_WORKER: usize = 4;
/// How long an admitted request may wait for a slot before the hub is told to go elsewhere.
const SLOT_WAIT: std::time::Duration = std::time::Duration::from_secs(60);

pub fn router(server: MlServer) -> Router {
    Router::new()
        .route(&format!("/{}", remote::PING), get(ping))
        .route(
            &format!("/{}", remote::CLAP_AUDIO),
            post(clap_audio).layer(DefaultBodyLimit::max(remote::MAX_BODY_BYTES)),
        )
        .route(
            &format!("/{}", remote::FILE),
            post(file).layer(DefaultBodyLimit::max(remote::MAX_FILE_BYTES)),
        )
        // Runs before any handler extracts the body: a caller without the key or past the
        // admission limit never gets its body read.
        .route_layer(middleware::from_fn_with_state(server.clone(), gate))
        // For container health checks; says nothing about the server.
        .route("/health", get(|| async { "ok" }))
        .with_state(server)
}

async fn gate(State(server): State<MlServer>, request: Request, next: Next) -> Response {
    if let Some(refused) = server.refuse(request.headers()) {
        return refused;
    }
    let Ok(admitted) = server.admitted.clone().try_acquire_owned() else {
        return (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response();
    };
    let response = next.run(request).await;
    drop(admitted);
    response
}

async fn ping(State(server): State<MlServer>) -> Response {
    axum::Json((*server.info).clone()).into_response()
}

async fn clap_audio(State(server): State<MlServer>, body: Bytes) -> Response {
    let (values, _) = match remote::decode_windows(&body) {
        Ok(decoded) => decoded,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let permit = match tokio::time::timeout(SLOT_WAIT, server.permits.clone().acquire_owned()).await
    {
        Ok(Ok(permit)) => permit,
        _ => return (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response(),
    };
    let model = server.model.clone();
    let result = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        // One window at a time, like the hub's own loop: the same input gives the same output.
        let mut out = Vec::with_capacity(values.len() / WINDOW_VALUES * CLAP_EMBEDDING_DIM);
        for window in values.as_chunks::<WINDOW_VALUES>().0 {
            out.extend_from_slice(&model.infer_window(window)?);
        }
        Ok::<_, String>(out)
    })
    .await;
    match result {
        Ok(Ok(out)) => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            remote::encode(&out),
        )
            .into_response(),
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "CLAP audio inference failed");
            (StatusCode::INTERNAL_SERVER_ERROR, e).into_response()
        }
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Why a whole file got no answer.
enum FileError {
    /// The file does not decode: 422, the hub analyses it itself.
    Undecodable(String),
    /// The model failed: 500.
    Failed(String),
}

/// `?ext=` of a whole-file request.
fn ext_of(uri: &axum::http::Uri) -> Option<String> {
    uri.query()?
        .split('&')
        .find_map(|pair| pair.strip_prefix("ext="))
        .and_then(remote::file_ext)
}

async fn file(State(server): State<MlServer>, uri: axum::http::Uri, body: Bytes) -> Response {
    let (model, ext, file) = (
        server.model.clone(),
        ext_of(&uri),
        Arc::<[u8]>::from(&body[..]),
    );
    // Decode on a CPU slot, then infer on a model slot: many files decode while the model runs.
    // What our decoder cannot read (HE-AAC, odd containers) ffmpeg decodes to a WAV first.
    let decode = move || {
        let (windows, dsp) = remote::decode_file(file.clone(), ext.as_deref())
            .or_else(|ours| {
                let wav = crate::ml_ffmpeg::to_wav(&file)
                    .map_err(|ffmpeg| format!("{ours}; ffmpeg: {ffmpeg}"))?;
                tracing::debug!(error = %ours, "decoded with ffmpeg");
                remote::decode_file(wav.into(), Some("wav"))
            })
            .map_err(FileError::Undecodable)?;
        if windows.is_empty() {
            return Err(FileError::Undecodable("no audio".into()));
        }
        Ok((windows, dsp))
    };
    let (windows, dsp) = match blocking_in(&server.decoders, decode).await {
        Ok(decoded) => decoded,
        Err(refused) => return *refused,
    };
    let infer = move || {
        windows
            .iter()
            .map(|window| model.infer_window(window).map(|out| out.to_vec()))
            .collect::<Result<_, _>>()
            .map_err(FileError::Failed)
    };
    match blocking_in(&server.permits, infer).await {
        Ok(clap) => axum::Json(remote::FileAnswer { clap, dsp }).into_response(),
        Err(refused) => *refused,
    }
}

/// Runs `work` on a blocking thread holding one of `slots`; the error is the answer to send.
async fn blocking_in<T: Send + 'static>(
    slots: &Arc<Semaphore>,
    work: impl FnOnce() -> Result<T, FileError> + Send + 'static,
) -> Result<T, Box<Response>> {
    let permit = match tokio::time::timeout(SLOT_WAIT, slots.clone().acquire_owned()).await {
        Ok(Ok(permit)) => permit,
        _ => {
            return Err(Box::new(
                (StatusCode::SERVICE_UNAVAILABLE, "busy").into_response(),
            ));
        }
    };
    match tokio::task::spawn_blocking(move || {
        let _permit = permit;
        work()
    })
    .await
    {
        Ok(Ok(out)) => Ok(out),
        Ok(Err(FileError::Undecodable(e))) => Err(Box::new(
            (StatusCode::UNPROCESSABLE_ENTITY, e).into_response(),
        )),
        Ok(Err(FileError::Failed(e))) => {
            tracing::warn!(error = %e, "analysis of a whole file failed");
            Err(Box::new(
                (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
            ))
        }
        Err(_) => Err(Box::new(StatusCode::INTERNAL_SERVER_ERROR.into_response())),
    }
}

/// Loads the pinned CLAP audio model as the configuration says and serves until `shutdown`.
pub async fn run(
    config: &aether_core::config::Config,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> anyhow::Result<()> {
    let dir = config
        .clap_model_dir
        .clone()
        .context("AETHER_CLAP_MODEL_DIR must name the directory with music_audio.onnx")?;
    let clap = &config.clap_runtime;
    if let Some(mib) = clap.host_budget_mib {
        aether_ml::onnx::set_host_budget_bytes(mib * 1024 * 1024);
    }
    let provider = match clap.provider {
        aether_core::config::OnnxProvider::Cpu => ExecutionProvider::Cpu,
        aether_core::config::OnnxProvider::Cuda => ExecutionProvider::Cuda,
    };
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Files decoding at once: a quarter of the cores, at most the hub's tracks in flight.
    let decoders = (cores / 4).clamp(1, aether_ident::stages::embedding::REMOTE_IN_FLIGHT);
    let shape = aether_ident::EmbeddingParallelism::resolve(
        provider,
        cores,
        clap.pool_size,
        clap.intra_threads,
        clap.workers,
    );
    let cpu = aether_ident::EmbeddingParallelism::resolve(
        ExecutionProvider::Cpu,
        cores,
        None,
        None,
        None,
    );
    let provider_config = ProviderConfig {
        provider,
        cuda_device_id: clap.cuda_device_id.unwrap_or(0),
        cuda_lib_dir: clap.cuda_lib_dir.clone(),
        cuda_mem_limit_bytes: clap
            .cuda_mem_limit_mib
            .map(|mib| usize::try_from(mib * 1024 * 1024))
            .transpose()
            .context("AETHER_CUDA_MEM_LIMIT_MIB does not fit this platform")?,
        cpu_fallback: Some(aether_ml::onnx::PoolShape {
            pool_size: cpu.pool_size,
            intra_threads: Some(cpu.intra_threads),
        }),
    };
    let model = OnnxModel::ClapAudio;
    let session = tokio::task::spawn_blocking(move || {
        let bytes = aether_ml::verify_artifact(&dir, &OnnxModel::ClapAudio.descriptor())
            .map_err(|e| anyhow::anyhow!("CLAP audio model: {e}"))?;
        ClapAudioSession::from_verified_bytes_on(
            &bytes,
            shape.pool_size,
            Some(shape.intra_threads),
            &provider_config,
        )
        .map_err(|e| anyhow::anyhow!("CLAP audio model: {e}"))
    })
    .await??;
    let (provider_name, concurrent) = match session.provider() {
        ActiveProvider::Cuda { .. } => ("cuda", shape.pool_size),
        ActiveProvider::Cpu => ("cpu", shape.pool_size),
        ActiveProvider::CpuFallback { reason } => {
            tracing::warn!(%reason, "CUDA is unavailable; the ML server runs on the CPU");
            ("cpu", cpu.pool_size)
        }
    };
    let info = Info {
        service: remote::SERVICE.into(),
        protocol: remote::PROTOCOL,
        model_id: model.artifact_id().as_str().to_owned(),
        model_sha256: remote::hex(&model.expected_sha256()),
        provider: provider_name.into(),
    };
    let port = std::env::var("AETHER_ML_PORT")
        .ok()
        .map(|p| p.trim().parse::<u16>())
        .transpose()
        .context("AETHER_ML_PORT must be a port number")?
        .unwrap_or(DEFAULT_PORT);
    let api_key = std::env::var("AETHER_ML_API_KEY")
        .ok()
        .map(|k| k.trim().to_owned())
        .filter(|k| !k.is_empty());
    if let Some(key) = &api_key {
        remote::check_api_key(key).map_err(|e| anyhow::anyhow!("AETHER_ML_API_KEY: {e}"))?;
    }
    let addr = SocketAddr::new(config.bind_addr.ip(), port);
    // Without a key only this machine may call it (security review D-2).
    if api_key.is_none() && !addr.ip().is_loopback() {
        anyhow::bail!(
            "AETHER_ML_API_KEY is required when the ML server listens on {addr}: set one \
             (e.g. openssl rand -hex 32) or bind to loopback with AETHER_BIND_HOST=127.0.0.1"
        );
    }
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("binding {addr}"))?;
    tracing::info!(
        %addr,
        provider = provider_name,
        concurrent,
        decoders,
        api_key = api_key.is_some(),
        "aether ML server listening"
    );
    let app = router(
        MlServer::new(Arc::new(session), info, concurrent)
            .with_decoders(decoders)
            .with_api_key(api_key),
    );
    crate::serve::serve(listener, app, shutdown).await?;
    Ok(())
}
