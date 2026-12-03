//! `library_exclusions`: files deleted from the library while kept on disk (M10 S16, D-382). The
//! scanner passes over them until one is brought back.

use std::collections::HashSet;

use sqlx::PgPool;
use time::OffsetDateTime;

#[derive(Debug, Clone)]
pub struct Exclusion {
    pub path: String,
    pub title: String,
    pub artist_name: String,
    pub album_title: String,
    pub excluded_at: OffsetDateTime,
}

/// Every excluded path, for a scan to skip.
pub async fn paths(pool: &PgPool) -> sqlx::Result<HashSet<String>> {
    Ok(sqlx::query_scalar!("SELECT path FROM library_exclusions")
        .fetch_all(pool)
        .await?
        .into_iter()
        .collect())
}

/// Whether one path is excluded, for a single-file update.
pub async fn contains(pool: &PgPool, path: &str) -> sqlx::Result<bool> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS (SELECT 1 FROM library_exclusions WHERE path = $1) AS "e!""#,
        path
    )
    .fetch_one(pool)
    .await
}

/// All exclusions, newest first.
pub async fn list(pool: &PgPool) -> sqlx::Result<Vec<Exclusion>> {
    sqlx::query_as!(
        Exclusion,
        "SELECT path, title, artist_name, album_title, excluded_at
         FROM library_exclusions ORDER BY excluded_at DESC, path"
    )
    .fetch_all(pool)
    .await
}

/// Lifts an exclusion; `false` when there was none.
pub async fn remove(pool: &PgPool, path: &str) -> sqlx::Result<bool> {
    Ok(
        sqlx::query!("DELETE FROM library_exclusions WHERE path = $1", path)
            .execute(pool)
            .await?
            .rows_affected()
            > 0,
    )
}
