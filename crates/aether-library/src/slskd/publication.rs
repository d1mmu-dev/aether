//! Bridge from a completed transfer to safe publication and a durable library scanner job.
//! Roots and source mapping must be supplied explicitly by the transfer worker; no guessing.
use crate::ingest::{self, IngestError, Limits, RelPath};
use aether_db::{
    PgPool,
    slskd_downloads::{self as dl, FailureReason, Fence, Receipt},
};
use aether_jobs::{queue, worker::JobError};
use std::path::PathBuf;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub struct Roots {
    pub completed: PathBuf,
    pub music: PathBuf,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Published,
    PublishedNotDurable,
    /// The file was committed, but this attempt could not record it. Never copy again blindly.
    Unrecorded(Receipt),
    Failed(FailureReason),
    Skipped,
    Cancelled,
    NeedsReconcile,
}
fn db(error: sqlx::Error) -> JobError {
    tracing::warn!(%error, "download publication state failed");
    JobError::Retry("download publication state failed".into())
}

/// A valid queue fence and `remote_succeeded` state are required. On DB failure after the
/// filesystem commit the row stays `publishing`; the next claim must reconcile, not recopy.
pub async fn publish(
    pool: &PgPool,
    fence: Fence,
    roots: Roots,
    source: RelPath,
    cancel: &CancellationToken,
) -> Result<Outcome, JobError> {
    if cancel.is_cancelled() {
        return Err(JobError::Retry("publication stopped before start".into()));
    }
    let Some(row) = dl::load(pool, fence.id()).await.map_err(db)? else {
        return Ok(Outcome::Skipped);
    };
    let dest = match RelPath::parse(&row.dest_rel) {
        Ok(dest) => dest,
        Err(_) => {
            return Ok(
                if dl::mark_failed(pool, fence, FailureReason::IngestFailed)
                    .await
                    .map_err(db)?
                {
                    Outcome::Failed(FailureReason::IngestFailed)
                } else {
                    Outcome::Skipped
                },
            );
        }
    };
    if !dl::begin_publish(pool, fence).await.map_err(db)? {
        return Ok(
            if dl::cancel_before_publish(pool, fence).await.map_err(db)? {
                Outcome::Cancelled
            } else {
                Outcome::Skipped
            },
        );
    }
    let stop = Arc::new(AtomicBool::new(cancel.is_cancelled()));
    let thread_stop = stop.clone();
    let mut copy = tokio::task::spawn_blocking(move || {
        ingest::ingest_file(
            &roots.completed,
            &source,
            &roots.music,
            &dest,
            Limits {
                max_bytes: row.max_bytes,
                expected_size: Some(row.expected_size),
            },
            &thread_stop,
        )
    });
    let mut ticks = tokio::time::interval(Duration::from_millis(50));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut monitor_failed = false;
    // Never abandon a blocking publisher: signal stop and await its actual commit outcome.
    let result = loop {
        tokio::select! {
            got=&mut copy=>break got.map_err(|_|JobError::Retry("publication task interrupted".into()))?,
            _=cancel.cancelled(), if !stop.load(Ordering::Relaxed)=> { stop.store(true,Ordering::Relaxed); }
            _=ticks.tick(), if !stop.load(Ordering::Relaxed)=> {
                match tokio::time::timeout(Duration::from_secs(2),dl::publication_allowed(pool,fence)).await {
                    Ok(Ok(true))=>{},
                    Ok(Ok(false))=>stop.store(true,Ordering::Relaxed),
                    _=>{ monitor_failed=true; stop.store(true,Ordering::Relaxed); }
                }
            }
        }
    };
    let (published, durable) = match result {
        Ok(got) => (got, true),
        Err(IngestError::PublishedNotDurable { receipt, .. }) => (receipt, false),
        Err(IngestError::Cancelled) => {
            if monitor_failed {
                return Err(JobError::Retry("publication monitor interrupted".into()));
            }
            if dl::mark_cancelled(pool, fence).await.map_err(db)? {
                return Ok(Outcome::Cancelled);
            }
            return Ok(
                if dl::mark_needs_reconcile(pool, fence, dl::ReconcileReason::PublishInterrupted)
                    .await
                    .map_err(db)?
                {
                    Outcome::NeedsReconcile
                } else {
                    Outcome::Skipped
                },
            );
        }
        Err(error) => {
            let reason = match error {
                IngestError::AlreadyExists => FailureReason::DestinationExists,
                IngestError::NotFound => FailureReason::SourceMissing,
                _ => FailureReason::IngestFailed,
            };
            return Ok(if dl::mark_failed(pool, fence, reason).await.map_err(db)? {
                Outcome::Failed(reason)
            } else {
                Outcome::Skipped
            });
        }
    };
    let receipt = Receipt {
        bytes: published.bytes,
        sha256: published.sha256,
    };
    let mut tx = pool.begin().await.map_err(db)?;
    if !dl::finish_publish_tx(&mut tx, fence, receipt, durable)
        .await
        .map_err(db)?
    {
        return Ok(Outcome::Unrecorded(receipt));
    }
    if durable {
        queue::enqueue_tx(
            &mut tx,
            crate::jobs::QUEUE,
            serde_json::json!({"kind":"path","path":row.dest_rel}),
            crate::jobs::MAX_ATTEMPTS,
        )
        .await
        .map_err(db)?;
    }
    tx.commit().await.map_err(db)?;
    Ok(if durable {
        Outcome::Published
    } else {
        Outcome::PublishedNotDurable
    })
}
