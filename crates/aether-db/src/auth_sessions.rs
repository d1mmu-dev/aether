//! Server-side sign-in sessions (audit A-2): one row per sign-in, holding the SHA-256 of its
//! opaque refresh token. See migration 0076.

use aether_core::profile::{AccountId, ProfileId};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

/// A live session: whose it is and which profile its refreshes act as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    pub account: AccountId,
    pub profile: ProfileId,
    /// The account's token version the session was made (or carried over) at.
    pub token_version: i32,
}

/// What presenting a refresh token found.
#[derive(Debug, PartialEq, Eq)]
pub enum Rotation {
    /// The current token: replaced by the new one.
    Rotated(Session),
    /// The token just replaced, within the grace period (two tabs refreshing at once): the
    /// session stays as it is and the caller issues an access token only.
    Grace(Session),
    /// A token replaced longer ago: someone kept a copy. The session is gone.
    Reused,
    /// No session has it (signed out, expired, or never issued).
    Unknown,
}

/// The maximum stored user-agent length.
pub const MAX_USER_AGENT: usize = 200;

pub async fn create(
    pool: &PgPool,
    account: AccountId,
    profile: ProfileId,
    token_version: i32,
    refresh_hash: &[u8; 32],
    ttl: Duration,
    user_agent: Option<&str>,
) -> sqlx::Result<Uuid> {
    let id = Uuid::now_v7();
    let agent = user_agent.map(|a| a.chars().take(MAX_USER_AGENT).collect::<String>());
    // Expired rows go on every sign-in, so the table holds only live sessions.
    sqlx::query("DELETE FROM auth_sessions WHERE expires_at < now()")
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO auth_sessions
             (id, account_id, profile_id, token_version, refresh_hash, expires_at, user_agent)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(account.into_uuid())
    .bind(profile.into_uuid())
    .bind(token_version)
    .bind(&refresh_hash[..])
    .bind(OffsetDateTime::now_utc() + ttl)
    .bind(agent)
    .execute(pool)
    .await?;
    Ok(id)
}

fn session(row: (Uuid, Uuid, Uuid, i32)) -> Session {
    Session {
        id: row.0,
        account: AccountId::new(row.1),
        profile: ProfileId::new(row.2),
        token_version: row.3,
    }
}

/// Swaps `presented` for `next` when it is the session's current token; see [`Rotation`].
/// `ttl` restarts with each use; `grace` is how long the replaced token still counts.
pub async fn rotate(
    pool: &PgPool,
    presented: &[u8; 32],
    next: &[u8; 32],
    ttl: Duration,
    grace: Duration,
) -> sqlx::Result<Rotation> {
    let mut tx = pool.begin().await?;
    let current: Option<(Uuid, Uuid, Uuid, i32)> = sqlx::query_as(
        "UPDATE auth_sessions
            SET previous_hash = refresh_hash, refresh_hash = $2, rotated_at = now(),
                last_used_at = now(), expires_at = $3
          WHERE refresh_hash = $1 AND expires_at > now()
          RETURNING id, account_id, profile_id, token_version",
    )
    .bind(&presented[..])
    .bind(&next[..])
    .bind(OffsetDateTime::now_utc() + ttl)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = current {
        tx.commit().await?;
        return Ok(Rotation::Rotated(session(row)));
    }
    let previous: Option<(Uuid, Uuid, Uuid, i32, bool)> = sqlx::query_as(
        "SELECT id, account_id, profile_id, token_version, rotated_at > now() - $2::interval
           FROM auth_sessions
          WHERE previous_hash = $1 AND expires_at > now()
          FOR UPDATE",
    )
    .bind(&presented[..])
    .bind(format!("{} seconds", grace.whole_seconds()))
    .fetch_optional(&mut *tx)
    .await?;
    let outcome = match previous {
        Some((id, account, profile, version, true)) => {
            Rotation::Grace(session((id, account, profile, version)))
        }
        Some((id, ..)) => {
            sqlx::query("DELETE FROM auth_sessions WHERE id = $1")
                .bind(id)
                .execute(&mut *tx)
                .await?;
            Rotation::Reused
        }
        None => Rotation::Unknown,
    };
    tx.commit().await?;
    Ok(outcome)
}

/// Whether session `id` of `account` is live and acts as `profile`.
pub async fn is_live(
    pool: &PgPool,
    id: Uuid,
    account: AccountId,
    profile: ProfileId,
) -> sqlx::Result<bool> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM auth_sessions
                         WHERE id = $1 AND account_id = $2 AND profile_id = $3
                           AND expires_at > now())",
    )
    .bind(id)
    .bind(account.into_uuid())
    .bind(profile.into_uuid())
    .fetch_one(pool)
    .await
}

/// Moves session `id` of `account` to `profile` (a profile switch). False when it is gone.
pub async fn set_profile(
    pool: &PgPool,
    id: Uuid,
    account: AccountId,
    profile: ProfileId,
) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE auth_sessions SET profile_id = $3, last_used_at = now()
          WHERE id = $1 AND account_id = $2 AND expires_at > now()",
    )
    .bind(id)
    .bind(account.into_uuid())
    .bind(profile.into_uuid())
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Carries session `id` over to the account's new token `version` (the session that made the
/// change goes on; [`delete_account`] ends the others).
pub async fn set_version(pool: &PgPool, id: Uuid, version: i32) -> sqlx::Result<()> {
    sqlx::query("UPDATE auth_sessions SET token_version = $2 WHERE id = $1")
        .bind(id)
        .bind(version)
        .execute(pool)
        .await?;
    Ok(())
}

/// Signs one session out.
pub async fn delete(pool: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM auth_sessions WHERE id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Signs out the session holding `refresh_hash` (current or just replaced).
pub async fn delete_by_token(pool: &PgPool, refresh_hash: &[u8; 32]) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM auth_sessions WHERE refresh_hash = $1 OR previous_hash = $1")
        .bind(&refresh_hash[..])
        .execute(pool)
        .await?;
    Ok(())
}

/// Signs out every session of `account` except `keep`. Answers how many ended.
pub async fn delete_account(
    pool: &PgPool,
    account: AccountId,
    keep: Option<Uuid>,
) -> sqlx::Result<u64> {
    let done = sqlx::query(
        "DELETE FROM auth_sessions WHERE account_id = $1 AND ($2::uuid IS NULL OR id <> $2)",
    )
    .bind(account.into_uuid())
    .bind(keep)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}
