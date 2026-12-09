//! Queue-fenced slskd transfer phase. No queue handler or download route is registered here.
use aether_core::cipher::Cipher;
use aether_db::{
    PgPool, settings_kv,
    slskd_downloads::{self as dl, Download, FailureReason, Fence, ReconcileReason, State},
};
use aether_jobs::{queue::Job, worker::JobError};
use aether_net::{
    Net,
    slskd::{
        SlskdApiKey, SlskdUrl,
        transfers::{BatchRequest, CreateResult},
    },
};
use std::{sync::Arc, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

pub struct Context {
    pub pool: PgPool,
    pub cipher: Arc<Cipher>,
    pub net: Arc<Net>,
}
pub struct Ready {
    pub download: Download,
    pub fence: Fence,
}
fn db(error: sqlx::Error) -> JobError {
    tracing::warn!(%error, "download state unavailable");
    JobError::Retry("download state unavailable".into())
}
pub(super) async fn require_job(ctx: &Context, job: &Job, id: Uuid) -> Result<(), JobError> {
    let current:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM jobs WHERE id=$1 AND attempts=$2
        AND queue='slskd_download' AND payload->>'kind'='slskd_download' AND payload->>'downloadId'=$3::text
        AND state='running' AND locked_until>clock_timestamp())")
        .bind(job.id).bind(job.attempts).bind(id).fetch_one(&ctx.pool).await.map_err(db)?;
    if current {
        Ok(())
    } else {
        Err(JobError::Retry("transfer lease lost".into()))
    }
}
async fn reconcile(ctx: &Context, fence: Fence) -> Result<(), JobError> {
    dl::mark_needs_reconcile(&ctx.pool, fence, ReconcileReason::RemoteUnknown)
        .await
        .map_err(db)?;
    Ok(())
}
/// Recheck the actual queue lease and settings generation immediately before outgoing I/O.
async fn allowed(
    ctx: &Context,
    job: &Job,
    fence: Fence,
    cancel: &CancellationToken,
) -> Result<bool, JobError> {
    if cancel.is_cancelled() {
        return Err(JobError::Retry("transfer stopped".into()));
    }
    let leased: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM slskd_downloads d JOIN jobs j ON j.id=d.job_id
        WHERE d.id=$1 AND d.attempt=$2 AND j.id=$3 AND j.attempts=$4
          AND j.state='running' AND j.locked_until>clock_timestamp()
          AND j.queue='slskd_download' AND j.payload->>'kind'='slskd_download'
          AND j.payload->>'downloadId'=$1::text)",
    )
    .bind(fence.id())
    .bind(fence.attempt())
    .bind(job.id)
    .bind(job.attempts)
    .fetch_one(&ctx.pool)
    .await
    .map_err(db)?;
    if !leased {
        return Err(JobError::Retry("transfer lease lost".into()));
    }
    let Some(row) = dl::load(&ctx.pool, fence.id()).await.map_err(db)? else {
        return Ok(false);
    };
    if row.state == State::EnqueueSent && (row.cancel_requested || row.profile.is_none()) {
        dl::mark_needs_reconcile(&ctx.pool, fence, ReconcileReason::EnqueueUnknown)
            .await
            .map_err(db)?;
        return Ok(false);
    }
    let live = settings_kv::slskd_connection(&ctx.pool, &ctx.cipher)
        .await
        .map_err(db)?;
    if !live.enabled
        || live.url.as_deref() != Some(&row.slskd_origin)
        || live.generation != row.slskd_generation
    {
        if row.state == State::Requested {
            dl::mark_failed(&ctx.pool, fence, FailureReason::SettingsChanged)
                .await
                .map_err(db)?;
        } else {
            reconcile(ctx, fence).await?;
        }
        return Ok(false);
    }
    Ok(true)
}

// Absolute request budget survives job retries/restarts; queue wait does not reset it.
pub(super) async fn remaining(ctx: &Context, id: Uuid) -> Result<Duration, JobError> {
    let seconds:Option<f64>=sqlx::query_scalar("SELECT GREATEST(0,EXTRACT(EPOCH FROM (created_at+interval '10 minutes'-clock_timestamp())))::double precision FROM slskd_downloads WHERE id=$1")
        .bind(id).fetch_optional(&ctx.pool).await.map_err(db)?;
    Ok(seconds
        .and_then(|s| Duration::try_from_secs_f64(s).ok())
        .unwrap_or_default())
}

/// Drives a claimed queue job to an identified completed transfer. Its consumer supplies
/// verified completed-source mapping, calls publication, and only then completes the job.
pub async fn run(
    ctx: &Context,
    job: &Job,
    cancel: &CancellationToken,
) -> Result<Option<Ready>, JobError> {
    let outcome = run_inner(ctx, job, cancel).await?;
    let id = job.payload["downloadId"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .ok_or_else(|| JobError::Permanent("invalid download job".into()))?;
    // Do not let an expired attempt report successful completion, including after a CAS.
    require_job(ctx, job, id).await?;
    if cancel.is_cancelled() {
        return Err(JobError::Retry("transfer stopped".into()));
    }
    Ok(outcome)
}

async fn run_inner(
    ctx: &Context,
    job: &Job,
    cancel: &CancellationToken,
) -> Result<Option<Ready>, JobError> {
    if job.queue != super::QUEUE || job.payload["kind"] != "slskd_download" {
        return Err(JobError::Permanent("invalid download job".into()));
    }
    let id = job.payload["downloadId"]
        .as_str()
        .and_then(|s| Uuid::parse_str(s).ok())
        .filter(|id| !id.is_nil())
        .ok_or_else(|| JobError::Permanent("invalid download job".into()))?;
    if cancel.is_cancelled() {
        return Err(JobError::Retry("transfer stopped".into()));
    }
    require_job(ctx, job, id).await?;
    let Some(claimed) = dl::claim_for_job(&ctx.pool, id, job.id, job.attempts)
        .await
        .map_err(db)?
    else {
        require_job(ctx, job, id).await?;
        return Ok(None);
    };
    let fence = claimed.fence;
    if claimed.state == State::PublishedNotDurable {
        dl::mark_needs_reconcile(&ctx.pool, fence, ReconcileReason::NotDurable)
            .await
            .map_err(db)?;
        return Ok(None);
    }
    if claimed.state == State::NeedsReconcile {
        return Ok(None);
    }
    if !allowed(ctx, job, fence, cancel).await? {
        return Ok(None);
    }
    let Some(row) = dl::load(&ctx.pool, id).await.map_err(db)? else {
        return Ok(None);
    };
    if row.state == State::RemoteSucceeded {
        return Ok(Some(Ready {
            download: row,
            fence,
        }));
    }
    let snap = settings_kv::slskd_connection(&ctx.pool, &ctx.cipher)
        .await
        .map_err(db)?;
    let configured = (|| {
        let url = SlskdUrl::parse(snap.url.as_deref()?).ok()?;
        let key = match snap.api_key.as_deref() {
            Some(k) => Some(SlskdApiKey::new(k)?),
            None => None,
        };
        let client = ctx.net.slskd_transfers(&url, key.as_ref()).ok()?;
        let request = BatchRequest::new(
            row.batch_id,
            &row.remote_username,
            &row.remote_filename,
            row.expected_size,
        )
        .ok()?;
        Some((client, request))
    })();
    let Some((client, request)) = configured else {
        if row.state == State::Requested {
            dl::mark_failed(&ctx.pool, fence, FailureReason::RemoteRejected)
                .await
                .map_err(db)?;
        } else {
            reconcile(ctx, fence).await?;
        }
        return Ok(None);
    };
    if row.state == State::Requested {
        if remaining(ctx, id).await?.is_zero() {
            dl::mark_failed(&ctx.pool, fence, FailureReason::TimedOut)
                .await
                .map_err(db)?;
            return Ok(None);
        }
        if !dl::mark_enqueue_sent(&ctx.pool, fence).await.map_err(db)? {
            return Ok(None);
        }
        if !allowed(ctx, job, fence, cancel).await? {
            return Ok(None);
        }
        let created = tokio::select! {
            _=cancel.cancelled()=>return Err(JobError::Retry("transfer stopped during creation".into())),
            result=tokio::time::timeout(remaining(ctx,id).await?,client.create(&request))=>result.ok(),
        };
        match created {
            Some(Ok(CreateResult::Enqueued(t))) => {
                if !dl::mark_remote_active(&ctx.pool, fence, t.id)
                    .await
                    .map_err(db)?
                {
                    return Ok(None);
                }
            }
            Some(Ok(CreateResult::Failed)) => {
                dl::mark_failed(&ctx.pool, fence, FailureReason::RemoteRejected)
                    .await
                    .map_err(db)?;
                return Ok(None);
            }
            _ => {
                dl::mark_needs_reconcile(&ctx.pool, fence, ReconcileReason::EnqueueUnknown)
                    .await
                    .map_err(db)?;
                return Ok(None);
            }
        }
    }
    loop {
        if !allowed(ctx, job, fence, cancel).await? {
            return Ok(None);
        }
        let Some(row) = dl::load(&ctx.pool, id).await.map_err(db)? else {
            return Ok(None);
        };
        if row.state != State::RemoteActive {
            return Ok(None);
        }
        let Some(transfer) = row.remote_transfer_id else {
            reconcile(ctx, fence).await?;
            return Ok(None);
        };
        let budget = remaining(ctx, id).await?;
        if row.cancel_requested || row.profile.is_none() || budget.is_zero() {
            if !allowed(ctx, job, fence, cancel).await? {
                return Ok(None);
            }
            let result = tokio::select! {
                _=cancel.cancelled()=>return Err(JobError::Retry("transfer stopped during cancellation".into())),
                result=client.cancel(&request,transfer)=>result,
            };
            if result.is_err() {
                reconcile(ctx, fence).await?;
            } else if row.cancel_requested || row.profile.is_none() {
                dl::mark_cancelled(&ctx.pool, fence).await.map_err(db)?;
            } else {
                dl::mark_failed(&ctx.pool, fence, FailureReason::TimedOut)
                    .await
                    .map_err(db)?;
            }
            return Ok(None);
        }
        let status = tokio::select! {
            _=cancel.cancelled()=>return Err(JobError::Retry("transfer stopped during poll".into())),
            result=tokio::time::timeout(budget,client.transfer(&request,transfer))=>match result {
                Ok(Ok(t))=>t,
                Err(_)=>continue,
                Ok(Err(_))=>{ reconcile(ctx,fence).await?; return Ok(None); }
            }
        };
        if remaining(ctx, id).await?.is_zero() {
            continue;
        }
        if !allowed(ctx, job, fence, cancel).await? {
            return Ok(None);
        }
        let latest = dl::load(&ctx.pool, id).await.map_err(db)?;
        if latest
            .as_ref()
            .is_none_or(|r| r.cancel_requested || r.profile.is_none())
        {
            continue;
        }
        let flags: Vec<_> = status.state.split(',').map(str::trim).collect();
        if flags.len() == 2 && flags.contains(&"Completed") && flags.contains(&"Succeeded") {
            if status.bytes_transferred != row.expected_size {
                reconcile(ctx, fence).await?;
                return Ok(None);
            }
            if !dl::mark_remote_succeeded(&ctx.pool, fence)
                .await
                .map_err(db)?
            {
                return Ok(None);
            }
            let download = dl::load(&ctx.pool, id)
                .await
                .map_err(db)?
                .ok_or_else(|| JobError::Retry("download disappeared".into()))?;
            return Ok(Some(Ready { download, fence }));
        }
        if flags.len() == 2
            && flags.contains(&"Completed")
            && flags.iter().any(|f| {
                matches!(
                    *f,
                    "Cancelled" | "TimedOut" | "Errored" | "Rejected" | "Aborted"
                )
            })
        {
            dl::mark_failed(&ctx.pool, fence, FailureReason::RemoteFailed)
                .await
                .map_err(db)?;
            return Ok(None);
        }
        let pending = (flags.len() == 1
            && matches!(
                flags[0],
                "None" | "Requested" | "Queued" | "Initializing" | "InProgress"
            ))
            || (flags.len() == 2
                && flags.contains(&"Queued")
                && flags.iter().any(|f| matches!(*f, "Locally" | "Remotely")));
        if !pending {
            reconcile(ctx, fence).await?;
            return Ok(None);
        }
        tokio::select! {
            _=cancel.cancelled()=>return Err(JobError::Retry("transfer stopped".into())),
            _=tokio::time::sleep(Duration::from_secs(1))=>{}
        }
    }
}
