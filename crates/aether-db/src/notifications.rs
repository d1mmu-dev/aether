//! Notifications (M8, D-393; upstream `notificationService.ts`): a profile's alerts. Rows with a
//! group key are one per (profile, key): a new event replaces the row (unread again), an
//! identical repeat is dropped unless `renotify`, and [`resolve`] deletes it once its cause is
//! gone. Every change returns what the caller needs to tell the profile's open streams.

use aether_core::profile::ProfileId;
use serde::Serialize;
use serde_json::Value;
use sqlx::{FromRow, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// How many rows the tray lists (upstream `take: 100`).
pub const LIST_LIMIT: i64 = 100;

#[derive(Debug, Clone, PartialEq, Serialize, FromRow)]
#[serde(rename_all = "camelCase")]
pub struct Notification {
    pub id: Uuid,
    #[serde(rename = "userId")]
    pub profile_id: Uuid,
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub message: Option<String>,
    pub metadata: Option<Value>,
    pub read: bool,
    pub cleared: bool,
    pub group_key: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}

const COLUMNS: &str =
    "id, profile_id, type AS kind, title, message, metadata, read, cleared, group_key, created_at";

/// A new alert.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct New {
    pub kind: String,
    pub title: String,
    pub message: Option<String>,
    pub metadata: Option<Value>,
    /// One row per profile per key: a new alert replaces the old one.
    pub group_key: Option<String>,
    /// With a group key: an identical repeat still comes back unread (an answer to something the
    /// person just did).
    pub renotify: bool,
}

/// Stores `alert` for `profile`. `None` when it was an identical repeat that changes nothing.
pub async fn create(
    pool: &PgPool,
    profile: Uuid,
    alert: &New,
) -> sqlx::Result<Option<Notification>> {
    let Some(key) = alert.group_key.as_deref() else {
        let row = sqlx::query_as(&format!(
            "INSERT INTO notifications (id, profile_id, type, title, message, metadata)
             VALUES ($1, $2, $3, $4, $5, $6) RETURNING {COLUMNS}"
        ))
        .bind(Uuid::now_v7())
        .bind(profile)
        .bind(&alert.kind)
        .bind(&alert.title)
        .bind(&alert.message)
        .bind(&alert.metadata)
        .fetch_one(pool)
        .await?;
        return Ok(Some(row));
    };
    // The upsert changes the row only when something differs (or `renotify`); jsonb compares by
    // value, so key order does not matter.
    sqlx::query_as(&format!(
        "INSERT INTO notifications (id, profile_id, type, title, message, metadata, group_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (profile_id, group_key) DO UPDATE
           SET type = EXCLUDED.type, title = EXCLUDED.title, message = EXCLUDED.message,
               metadata = EXCLUDED.metadata, read = false, cleared = false, created_at = now()
         WHERE $8
            OR notifications.type IS DISTINCT FROM EXCLUDED.type
            OR notifications.title IS DISTINCT FROM EXCLUDED.title
            OR notifications.message IS DISTINCT FROM EXCLUDED.message
            OR notifications.metadata IS DISTINCT FROM EXCLUDED.metadata
         RETURNING {COLUMNS}"
    ))
    .bind(Uuid::now_v7())
    .bind(profile)
    .bind(&alert.kind)
    .bind(&alert.title)
    .bind(&alert.message)
    .bind(&alert.metadata)
    .bind(key)
    .bind(alert.renotify)
    .fetch_optional(pool)
    .await
}

/// The main profiles of every admin account: where administrator alerts go.
pub async fn admin_profiles(pool: &PgPool) -> sqlx::Result<Vec<ProfileId>> {
    let rows: Vec<(Uuid,)> = sqlx::query_as(
        "SELECT pr.id FROM profiles pr JOIN users u ON u.id = pr.user_id
         WHERE u.role = 'admin' AND pr.kind = 'main' ORDER BY pr.id",
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|r| ProfileId::new(r.0)).collect())
}

/// Deletes every profile's alert under `key` (its cause is gone). Answers (profile, id) of each.
pub async fn resolve(pool: &PgPool, key: &str) -> sqlx::Result<Vec<(ProfileId, Uuid)>> {
    let rows: Vec<(Uuid, Uuid)> =
        sqlx::query_as("DELETE FROM notifications WHERE group_key = $1 RETURNING profile_id, id")
            .bind(key)
            .fetch_all(pool)
            .await?;
    Ok(rows
        .into_iter()
        .map(|r| (ProfileId::new(r.0), r.1))
        .collect())
}

/// Deletes one profile's alert under `key`.
pub async fn resolve_for(pool: &PgPool, profile: Uuid, key: &str) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar(
        "DELETE FROM notifications WHERE profile_id = $1 AND group_key = $2 RETURNING id",
    )
    .bind(profile)
    .bind(key)
    .fetch_optional(pool)
    .await
}

/// Deletes a profile's rows under the key prefix beyond the newest `keep`. Answers their ids.
pub async fn trim_group(
    pool: &PgPool,
    profile: Uuid,
    prefix: &str,
    keep: i64,
) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar(
        "DELETE FROM notifications WHERE id IN (
             SELECT id FROM notifications
             WHERE profile_id = $1 AND starts_with(group_key, $2)
             ORDER BY created_at DESC, id DESC OFFSET $3)
         RETURNING id",
    )
    .bind(profile)
    .bind(prefix)
    .bind(keep)
    .fetch_all(pool)
    .await
}

/// The tray: rows not cleared, newest first.
pub async fn list(pool: &PgPool, profile: Uuid) -> sqlx::Result<Vec<Notification>> {
    sqlx::query_as(&format!(
        "SELECT {COLUMNS} FROM notifications WHERE profile_id = $1 AND NOT cleared
         ORDER BY created_at DESC, id DESC LIMIT $2"
    ))
    .bind(profile)
    .bind(LIST_LIMIT)
    .fetch_all(pool)
    .await
}

pub async fn unread_count(pool: &PgPool, profile: Uuid) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM notifications WHERE profile_id = $1 AND NOT cleared AND NOT read",
    )
    .bind(profile)
    .fetch_one(pool)
    .await
}

/// Marks one row read (`Some(id)`) or every row in the tray. Another profile's row is untouched.
pub async fn mark_read(pool: &PgPool, profile: Uuid, id: Option<Uuid>) -> sqlx::Result<u64> {
    let done = sqlx::query(
        "UPDATE notifications SET read = true
         WHERE profile_id = $1 AND NOT cleared AND ($2::uuid IS NULL OR id = $2)",
    )
    .bind(profile)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

/// Hides one row (`Some(id)`) or every row from the tray; they stay stored.
pub async fn clear(pool: &PgPool, profile: Uuid, id: Option<Uuid>) -> sqlx::Result<u64> {
    let done = sqlx::query(
        "UPDATE notifications SET cleared = true
         WHERE profile_id = $1 AND ($2::uuid IS NULL OR id = $2)",
    )
    .bind(profile)
    .bind(id)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

/// Every group key in use that starts with `prefix`.
pub async fn group_keys(pool: &PgPool, prefix: &str) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT DISTINCT group_key FROM notifications WHERE starts_with(group_key, $1)",
    )
    .bind(prefix)
    .fetch_all(pool)
    .await
}
