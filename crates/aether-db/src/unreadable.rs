//! `unreadable_files`: library files the scanner could not read (M10 S16, D-383).

use sqlx::PgPool;
use time::OffsetDateTime;

#[derive(Debug, Clone)]
pub struct Unreadable {
    pub path: String,
    pub reason: String,
    pub seen_at: OffsetDateTime,
}

/// A full scan's list replaces the stored one.
pub async fn replace(pool: &PgPool, files: &[(String, String)]) -> sqlx::Result<()> {
    let (paths, reasons): (Vec<String>, Vec<String>) = files.iter().cloned().unzip();
    let mut tx = pool.begin().await?;
    sqlx::query!("DELETE FROM unreadable_files")
        .execute(&mut *tx)
        .await?;
    sqlx::query!(
        "INSERT INTO unreadable_files (path, reason)
         SELECT * FROM unnest($1::text[], $2::text[]) ON CONFLICT (path) DO NOTHING",
        &paths,
        &reasons
    )
    .execute(&mut *tx)
    .await?;
    tx.commit().await
}

/// One file event: `Some(reason)` records the path, `None` drops it.
pub async fn set(pool: &PgPool, path: &str, reason: Option<&str>) -> sqlx::Result<()> {
    match reason {
        Some(reason) => {
            sqlx::query!(
                "INSERT INTO unreadable_files (path, reason) VALUES ($1, $2)
                 ON CONFLICT (path) DO UPDATE SET reason = EXCLUDED.reason, seen_at = now()",
                path,
                reason
            )
            .execute(pool)
            .await?;
        }
        None => {
            sqlx::query!("DELETE FROM unreadable_files WHERE path = $1", path)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

/// Every unreadable file, by path.
pub async fn list(pool: &PgPool) -> sqlx::Result<Vec<Unreadable>> {
    sqlx::query_as!(
        Unreadable,
        "SELECT path, reason, seen_at FROM unreadable_files ORDER BY path"
    )
    .fetch_all(pool)
    .await
}
