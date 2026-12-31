//! The embedded vertigo SSR server for `aether-web` (M9 spec §3, §6.1, §12).
//!
//! `vertigo_cli::serve::run` runs in this process on a loopback port; wasmtime executes the
//! `aether-web` wasm for every server-rendered page and [`crate::web_proxy`] forwards the
//! `aether-web` routes to it.
//!
//! **Liveness: crash and restart (owner decision).** Once the SSR server is up, its task
//! ending for any reason other than a requested shutdown (a panic, an error such as a failed
//! bind, or a quiet return) is fatal: [`WebSsr::failed`] resolves and `main` exits non-zero,
//! so the container's restart policy brings the whole process back. There is no mode that
//! keeps serving the other routes while `aether-web` answers 5xx.

use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, anyhow, bail};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use vertigo_cli::CommonOpts;
use vertigo_cli::serve::{MountConfig, MountConfigBuilder, ServeOpts, ServeOptsInner};

use crate::web_proxy::WebProxy;

/// The `aether` subcommand that compiles the SSR module in a child process (D-407).
pub const PRECOMPILE_SUBCOMMAND: &str = "precompile-ssr";

/// `aether precompile-ssr <build dir> <out>`: the process exit code (0 when written).
pub fn precompile_main(mut args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let (Some(dir), Some(out)) = (args.next(), args.next()) else {
        eprintln!("usage: aether {PRECOMPILE_SUBCOMMAND} <build dir> <out>");
        return 2;
    };
    // vertigo logs why it failed; its error is only a code.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    match mount(Path::new(&dir)).and_then(|mount| {
        mount
            .save_compiled_wasm(PathBuf::from(out))
            .map_err(|e| anyhow!("{e:?}"))
    }) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

/// The `vertigo build` output in `build_dir`, read from its `index.json`.
fn mount(build_dir: &Path) -> anyhow::Result<MountConfig> {
    let dir = utf8(build_dir)?;
    MountConfigBuilder::new("/", dir)
        .build()
        .map_err(|e| anyhow!("{dir} is not a `vertigo build` output (no usable index.json): {e:?}"))
}

fn utf8(build_dir: &Path) -> anyhow::Result<&str> {
    build_dir
        .to_str()
        .ok_or_else(|| anyhow!("AETHER_WEB_BUILD_DIR is not valid UTF-8"))
}

/// The SSR module in `cache_dir` for [`WebSsr::start`] to load (D-407), compiled there first by a
/// child process when this wasm and binary have none. Compiling in this process would leave
/// Cranelift's peak heap (~100-300 MB, more with more cores) held by glibc for good. A failure
/// is logged and the server compiles in process.
pub async fn precompile(build_dir: &Path, cache_dir: &Path) -> Option<PathBuf> {
    match precompiled(build_dir, cache_dir).await {
        Ok(module) => Some(module),
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"), "SSR module not precompiled, compiling in process");
            None
        }
    }
}

async fn precompiled(build_dir: &Path, cache_dir: &Path) -> anyhow::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let wasm = PathBuf::from(mount(build_dir)?.get_wasm_fs_path());
    let exe = std::env::current_exe().context("locating this binary")?;
    // The module is the wasm compiled by this binary's wasmtime: both name the file.
    let mut key = Sha256::new();
    key.update(
        tokio::fs::read(&wasm)
            .await
            .with_context(|| format!("reading {}", wasm.display()))?,
    );
    let meta = tokio::fs::metadata(&exe).await?;
    key.update(meta.len().to_le_bytes());
    key.update(format!("{:?}", meta.modified().ok()));
    let name = format!("ssr-{}.cwasm", &hex::encode(key.finalize())[..16]);
    let module = cache_dir.join(&name);
    if tokio::fs::try_exists(&module).await? {
        return Ok(module);
    }
    tokio::fs::create_dir_all(cache_dir)
        .await
        .with_context(|| format!("creating {}", cache_dir.display()))?;
    let started = std::time::Instant::now();
    let status = tokio::process::Command::new(&exe)
        .arg(PRECOMPILE_SUBCOMMAND)
        .arg(build_dir)
        .arg(&module)
        .kill_on_drop(true)
        .status()
        .await
        .context("starting the SSR compile process")?;
    if !status.success() {
        bail!("the SSR compile process failed: {status}");
    }
    tracing::info!(module = %module.display(), secs = started.elapsed().as_secs(), "SSR module compiled");
    // Older modules (another release) are of no further use.
    let mut dir = tokio::fs::read_dir(cache_dir).await?;
    while let Some(entry) = dir.next_entry().await? {
        let other = entry.file_name();
        let other = other.to_string_lossy();
        if other.starts_with("ssr-") && *other != *name {
            let _ = tokio::fs::remove_file(entry.path()).await;
        }
    }
    Ok(module)
}

/// The public paths of the build's files, the only assets the proxy lets through: the wasm and
/// `wasm_run.js` that `index.json` names, and the chunks `wasm_run.js` imports from next to it.
fn assets(build_dir: &Path) -> anyhow::Result<Vec<String>> {
    let mount = mount(build_dir)?;
    let run_js = mount.get_run_js_http_path();
    let base = run_js.rsplit_once('/').map_or("", |(base, _)| base);
    let mut assets = vec![mount.get_wasm_http_path()];
    for entry in std::fs::read_dir(build_dir)? {
        let name = entry?.file_name();
        if let Some(name) = name.to_str().filter(|name| name.ends_with(".js")) {
            assets.push(format!("{base}/{name}"));
        }
    }
    Ok(assets)
}

/// How long the first start may take: wasmtime compiles the wasm before the port opens.
const READY_TIMEOUT: Duration = Duration::from_secs(180);

/// How long a task that returned (without failing) waits for a shutdown request to explain it.
/// vertigo's server also stops on SIGTERM/Ctrl-C by itself, a moment before or after ours.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(2);

/// A running embedded SSR server and the watch over its task.
pub struct WebSsr {
    /// The allow-list proxy to put in front of `aether-server`'s routes.
    pub proxy: Arc<WebProxy>,
    watch: JoinHandle<Result<(), String>>,
}

impl WebSsr {
    /// Validates the build, claims `127.0.0.1:port`, starts the server and waits until it
    /// accepts connections. Any failure here is a startup failure.
    ///
    /// `build_dir` is the output of `vertigo build` (`index.json`, the `.wasm`, `wasm_run.*.js`).
    /// vertigo serves it under its own path as given, so a relative directory is relative to the
    /// working directory and an absolute one appears in the public asset URLs.
    /// `fetch_base` is the origin relative fetches made during rendering resolve against
    /// (`aether-server` itself, so `/api/...` reaches the real API).
    /// `compiled` is the SSR module from [`precompile`]; without a usable one it is compiled here.
    pub async fn start(
        build_dir: &Path,
        port: u16,
        fetch_base: String,
        compiled: Option<PathBuf>,
        shutdown: CancellationToken,
    ) -> anyhow::Result<Self> {
        let dest_dir = utf8(build_dir)?.to_owned();
        let assets = assets(build_dir)?;

        // vertigo would wait 20 s for a busy port and only then fail; say so at once instead.
        drop(
            TcpListener::bind((Ipv4Addr::LOCALHOST, port))
                .with_context(|| format!("the embedded SSR port 127.0.0.1:{port} is not free"))?,
        );

        let opts = ServeOpts {
            inner: ServeOptsInner {
                host: "127.0.0.1".into(),
                port,
                proxy: vec![],
                mount_point: "/".into(),
                env: vec![],
                wasm_preload: false,
                disable_hydration: false,
                ssr_fetch_base: Some(fetch_base),
                // Options since vertigo-cli 0.14, kept at the 0.13 behaviour: no SSR-readable cookies, every
                // cookie on SSR fetches, responses compressed per request rather than at startup.
                ssr_cookie: vec![],
                ssr_fetch_cookie: vec![],
                pretty_html: false,
                disable_compression: false,
                precompress: false,
                compiled_wasm: compiled,
                threads: Some(2),
            },
            common: CommonOpts {
                dest_dir,
                log_local_time: None,
            },
        };
        let watch = tokio::spawn(supervise(
            vertigo_cli::serve::run(opts, None),
            shutdown,
            SHUTDOWN_GRACE,
        ));

        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let deadline = tokio::time::Instant::now() + READY_TIMEOUT;
        loop {
            if watch.is_finished() {
                let why = match watch.await {
                    Ok(Err(why)) => why,
                    Ok(Ok(())) => "it stopped".into(),
                    Err(e) => format!("its watcher failed: {e}"),
                };
                bail!("the embedded SSR server did not start: {why}");
            }
            if tokio::net::TcpStream::connect(addr).await.is_ok() {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                watch.abort();
                bail!(
                    "the embedded SSR server was not listening on {addr} after {READY_TIMEOUT:?}"
                );
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        tracing::info!(%addr, "embedded aether-web SSR is up");
        Ok(Self {
            proxy: Arc::new(WebProxy::new(port, assets)),
            watch,
        })
    }

    /// A `WebSsr` over any task, supervised as the real one is. For tests of the liveness policy.
    pub fn from_task<F, E>(proxy: Arc<WebProxy>, task: F, shutdown: CancellationToken) -> Self
    where
        F: Future<Output = Result<(), E>> + Send + 'static,
        E: std::fmt::Debug + Send + 'static,
    {
        Self {
            proxy,
            watch: tokio::spawn(supervise(task, shutdown, SHUTDOWN_GRACE)),
        }
    }

    /// Resolves with the reason when the SSR server has died. Stays pending while it runs and
    /// after a requested shutdown, so it can sit in a `select!` next to the HTTP server.
    pub async fn failed(&mut self) -> anyhow::Error {
        match (&mut self.watch).await {
            Ok(Err(why)) => anyhow!("the embedded SSR server failed: {why}"),
            Ok(Ok(())) => std::future::pending().await,
            Err(e) => anyhow!("the embedded SSR watcher failed: {e}"),
        }
    }
}

/// Runs `task` and says how it ended. `Ok(())` only for a task that ended after `shutdown` was
/// requested (within `grace`); a panic, an error and a return nobody asked for are all `Err`.
pub async fn supervise<F, E>(
    task: F,
    shutdown: CancellationToken,
    grace: Duration,
) -> Result<(), String>
where
    F: Future<Output = Result<(), E>> + Send + 'static,
    E: std::fmt::Debug + Send + 'static,
{
    match tokio::spawn(task).await {
        Err(e) if e.is_panic() => Err("the task panicked".into()),
        Err(e) => Err(format!("the task was cancelled: {e}")),
        Ok(Err(e)) => Err(format!("the task returned an error: {e:?}")),
        Ok(Ok(())) => match tokio::time::timeout(grace, shutdown.cancelled()).await {
            Ok(()) => Ok(()),
            Err(_) => Err("the task returned although no shutdown was requested".into()),
        },
    }
}

/// Drives the HTTP `server` until it ends, and ends it when `shutdown` is requested or the SSR
/// server dies. A dead SSR server is the crash-and-restart case: `shutdown` is requested, the
/// server gets `grace` to drain, and the result is the error (so the process exits non-zero).
/// A server that ignores the shutdown request for longer than `grace` is abandoned.
pub async fn serve<S>(
    server: &mut S,
    ssr: Option<&mut WebSsr>,
    shutdown: &CancellationToken,
    grace: Duration,
) -> anyhow::Result<()>
where
    S: Future<Output = std::io::Result<()>> + Unpin,
{
    let ssr_died = async {
        match ssr {
            Some(ssr) => ssr.failed().await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        res = &mut *server => Ok(res?),
        () = shutdown.cancelled() => {
            // Backstop: a connection that ignores shutdown must not keep the process alive.
            match tokio::time::timeout(grace, &mut *server).await {
                Ok(res) => Ok(res?),
                Err(_) => {
                    tracing::warn!(?grace, "connections still open; exiting anyway");
                    Ok(())
                }
            }
        }
        why = ssr_died => {
            tracing::error!(error = %why, "exiting so the supervisor can restart aether");
            shutdown.cancel();
            let _ = tokio::time::timeout(grace, &mut *server).await;
            Err(why)
        }
    }
}
