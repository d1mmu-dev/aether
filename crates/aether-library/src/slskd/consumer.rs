//! Queue consumer joining the transfer phase to publication. Only the server registers it, and
//! only once an operator supplied an explicit completed-downloads directory.
use super::{
    publication::{self, Outcome, Roots},
    transfer::{self, Context},
};
use crate::ingest::{IngestError, RelPath, remote_file_name};
use crate::scan::LibraryRoot;
use aether_db::slskd_downloads::{self as dl, Download, FailureReason};
use aether_jobs::worker::{self, Handler, JobError};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Debug, thiserror::Error)]
pub enum RootsError {
    #[error("the {0} directory must be an absolute path to an existing directory")]
    Invalid(&'static str),
    #[error("the completed-downloads and music directories must not overlap")]
    Overlap,
}

/// Explicitly configured completed-downloads directory plus the music root. Layout is fixed:
/// `<completed>/<batch uuid>/<remote file name>`, the destination the adapter requests.
#[derive(Debug, Clone)]
pub struct Config {
    completed: PathBuf,
    music: LibraryRoot,
}

/// Both must be absolute existing directories, neither inside the other (after resolving
/// links); returns the resolved pair.
fn validate(completed: &Path, music: &Path) -> Result<(PathBuf, PathBuf), RootsError> {
    let resolve = |p: &Path, what| {
        if !p.is_absolute() {
            return Err(RootsError::Invalid(what));
        }
        std::fs::canonicalize(p)
            .ok()
            .filter(|c| c.is_dir())
            .ok_or(RootsError::Invalid(what))
    };
    let completed = resolve(completed, "completed-downloads")?;
    let music = resolve(music, "music")?;
    if completed.starts_with(&music) || music.starts_with(&completed) {
        return Err(RootsError::Overlap);
    }
    Ok((completed, music))
}

impl Config {
    /// A fixed music root. Nothing is inferred from `MUSIC_PATH` or from the batch destination.
    pub fn new(completed: &Path, music: &Path) -> Result<Self, RootsError> {
        let (completed, music) = validate(completed, music)?;
        Ok(Self {
            completed,
            music: LibraryRoot::new(music),
        })
    }

    /// Follows the shared library root, so a later switch of the library (organized copy)
    /// moves publication with the scanner. Validated now and again for every job.
    pub fn with_root(completed: &Path, music: LibraryRoot) -> Result<Self, RootsError> {
        let (completed, _) = validate(completed, &music.get())?;
        Ok(Self { completed, music })
    }

    /// The roots as they are for this job.
    fn roots(&self) -> Result<Roots, RootsError> {
        let (completed, music) = validate(&self.completed, &self.music.get())?;
        Ok(Roots { completed, music })
    }
}

/// Where the completed file of `download` lies below the completed directory.
pub fn source_path(download: &Download) -> Result<RelPath, IngestError> {
    let name = remote_file_name(&download.remote_filename)?;
    RelPath::parse(&format!(
        "{}/{}",
        download.batch_id.hyphenated(),
        name.as_str()
    ))
}

fn outcome(out: Outcome) -> Result<(), JobError> {
    match out {
        // Published rows and terminal settled states: nothing left for this queue job.
        // A non-durable receipt stays in its own state for explicit reconciliation.
        Outcome::Published
        | Outcome::PublishedNotDurable
        | Outcome::Failed(_)
        | Outcome::Skipped
        | Outcome::Cancelled
        | Outcome::NeedsReconcile => Ok(()),
        // Committed file that this attempt could not record: the next attempt finds the row
        // interrupted and reconciles it; it never copies again.
        Outcome::Unrecorded(_) => Err(JobError::Retry("publication was not recorded".into())),
    }
}

/// The `slskd_download` queue handler. The worker's heartbeat keeps the job lease through the
/// whole transfer and publication; the job completes only after publication settled the row.
pub fn handler(ctx: Context, config: Config) -> Handler {
    let (ctx, config) = (Arc::new(ctx), Arc::new(config));
    worker::handler_ctx(move |job, job_ctx| {
        let (ctx, config) = (ctx.clone(), config.clone());
        async move {
            let Some(ready) = transfer::run(&ctx, &job, &job_ctx.cancel).await? else {
                return Ok(());
            };
            let Ok(source) = source_path(&ready.download) else {
                dl::mark_failed(&ctx.pool, ready.fence, FailureReason::IngestFailed)
                    .await
                    .map_err(|_| JobError::Retry("download state unavailable".into()))?;
                return Ok(());
            };
            // The library root can be switched while the server runs: publish where the
            // scanner reads now, and retry (never publish elsewhere) while it is unusable.
            let roots = config
                .roots()
                .map_err(|e| JobError::Retry(format!("download roots unusable: {e}")))?;
            outcome(
                publication::publish(&ctx.pool, ready.fence, roots, source, &job_ctx.cancel)
                    .await?,
            )
        }
    })
}
