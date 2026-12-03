//! Atomic durable-request/queue binding. No worker is registered until orchestration is ready.
use aether_db::{
    PgPool,
    slskd_downloads::{self as dl, CreateError, CreateOutcome, NewDownload},
};
use uuid::Uuid;

pub mod consumer;
pub mod publication;
pub mod transfer;

pub const QUEUE: &str = "slskd_download";

/// One transaction stores/deduplicates the request and attaches exactly one queue job.
/// Existing work is returned unchanged, never authorized against new credentials here.
pub async fn enqueue(pool: &PgPool, new: &NewDownload) -> Result<CreateOutcome, CreateError> {
    let mut tx = pool.begin().await?;
    let outcome = dl::create_tx(&mut tx, new).await?;
    let id = match outcome {
        CreateOutcome::Created(id) | CreateOutcome::Existing(id) => id,
        CreateOutcome::Conflict => {
            tx.commit().await?;
            return Ok(outcome);
        }
    };
    let row: Option<(Option<Uuid>, String)> =
        sqlx::query_as("SELECT job_id, state FROM slskd_downloads WHERE id=$1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((job_id, state)) = row else {
        return Err(CreateError::ProfileGone);
    };
    if job_id.is_none() && state == "requested" {
        let job = aether_jobs::queue::enqueue_tx(
            &mut tx,
            QUEUE,
            serde_json::json!({"kind":"slskd_download", "downloadId":id}),
            5,
        )
        .await?;
        sqlx::query("UPDATE slskd_downloads SET job_id=$2 WHERE id=$1")
            .bind(id)
            .bind(job)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(outcome)
}
