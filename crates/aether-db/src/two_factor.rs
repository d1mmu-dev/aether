//! Two-factor sign-in rows (M8, D-391). The values are sealed by the caller; this module only
//! moves them, each change guarded so two requests cannot both win.

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use uuid::Uuid;

/// What a code check needs, read with the row locked until the transaction ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub secret: Vec<u8>,
    pub recovery: Option<Vec<u8>>,
    pub last_step: i64,
}

/// A setup waiting for its code.
#[derive(Debug, Clone, PartialEq)]
pub struct Pending {
    pub secret: Vec<u8>,
    pub made_at: OffsetDateTime,
    pub last_step: i64,
}

pub async fn is_on(pool: &PgPool, user: Uuid) -> sqlx::Result<bool> {
    let on: Option<bool> =
        sqlx::query_scalar("SELECT two_factor_secret IS NOT NULL FROM users WHERE id = $1")
            .bind(user)
            .fetch_optional(pool)
            .await?;
    Ok(on.unwrap_or(false))
}

/// The accounts with 2FA on, for the users list.
pub async fn accounts_on(pool: &PgPool) -> sqlx::Result<Vec<Uuid>> {
    sqlx::query_scalar("SELECT id FROM users WHERE two_factor_secret IS NOT NULL")
        .fetch_all(pool)
        .await
}

/// Keeps a new setup secret, replacing any waiting one. False when 2FA is already on.
pub async fn keep_pending(pool: &PgPool, user: Uuid, sealed: &[u8]) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE users SET two_factor_pending = $2, two_factor_pending_at = now()
         WHERE id = $1 AND two_factor_secret IS NULL",
    )
    .bind(user)
    .bind(sealed)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// The waiting setup, when 2FA is off and one waits.
pub async fn pending(pool: &PgPool, user: Uuid) -> sqlx::Result<Option<Pending>> {
    type Row = (Option<Vec<u8>>, Option<OffsetDateTime>, i64);
    let row: Option<Row> = sqlx::query_as(
        "SELECT two_factor_pending, two_factor_pending_at, two_factor_last_step
         FROM users WHERE id = $1 AND two_factor_secret IS NULL",
    )
    .bind(user)
    .fetch_optional(pool)
    .await?;
    Ok(row.and_then(|(secret, made_at, last_step)| {
        Some(Pending {
            secret: secret?,
            made_at: made_at?,
            last_step,
        })
    }))
}

/// Turns 2FA on with the setup secret checked (`expected`, still the one waiting), its recovery
/// list, and the step that proved it spent. False when it was turned on or set up again since.
pub async fn enable(
    pool: &PgPool,
    user: Uuid,
    expected: &[u8],
    secret: &[u8],
    recovery: &[u8],
    step: i64,
) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE users SET two_factor_secret = $3, two_factor_recovery = $4,
                two_factor_pending = NULL, two_factor_pending_at = NULL,
                two_factor_last_step = GREATEST(two_factor_last_step, $5)
         WHERE id = $1 AND two_factor_secret IS NULL AND two_factor_pending = $2",
    )
    .bind(user)
    .bind(expected)
    .bind(secret)
    .bind(recovery)
    .bind(step)
    .execute(pool)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// The secret, recovery list and last step, locking the row until `conn`'s transaction ends.
/// `None` when 2FA is off.
pub async fn lock(conn: &mut PgConnection, user: Uuid) -> sqlx::Result<Option<Stored>> {
    type Row = (Option<Vec<u8>>, Option<Vec<u8>>, i64);
    let row: Option<Row> = sqlx::query_as(
        "SELECT two_factor_secret, two_factor_recovery, two_factor_last_step
         FROM users WHERE id = $1 FOR UPDATE",
    )
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.and_then(|(secret, recovery, last_step)| {
        Some(Stored {
            secret: secret?,
            recovery,
            last_step,
        })
    }))
}

/// Marks `step` used. False when it, or a later one, was used already.
pub async fn spend_step(conn: &mut PgConnection, user: Uuid, step: i64) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE users SET two_factor_last_step = $2 WHERE id = $1 AND two_factor_last_step < $2",
    )
    .bind(user)
    .bind(step)
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// Replaces the recovery list (a code spent, or a new list).
pub async fn set_recovery(conn: &mut PgConnection, user: Uuid, sealed: &[u8]) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE users SET two_factor_recovery = $2 WHERE id = $1 AND two_factor_secret IS NOT NULL",
    )
    .bind(user)
    .bind(sealed)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Turns 2FA off: secret, list, waiting setup and spent step all cleared.
pub async fn disable(conn: &mut PgConnection, user: Uuid) -> sqlx::Result<bool> {
    let done = sqlx::query(
        "UPDATE users SET two_factor_secret = NULL, two_factor_recovery = NULL,
                two_factor_pending = NULL, two_factor_pending_at = NULL, two_factor_last_step = 0
         WHERE id = $1 AND two_factor_secret IS NOT NULL",
    )
    .bind(user)
    .execute(&mut *conn)
    .await?;
    Ok(done.rows_affected() == 1)
}

/// An admin's reset for a person who cannot sign in with it: 2FA off whatever its state, and every
/// session of the account ended. False when there is no such account.
pub async fn reset(pool: &PgPool, user: Uuid) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let done = sqlx::query(
        "UPDATE users SET two_factor_secret = NULL, two_factor_recovery = NULL,
                two_factor_pending = NULL, two_factor_pending_at = NULL, two_factor_last_step = 0,
                token_version = token_version + 1
         WHERE id = $1",
    )
    .bind(user)
    .execute(&mut *tx)
    .await?;
    crate::api_keys::delete_all_for_account(&mut tx, aether_core::profile::AccountId::new(user))
        .await?;
    tx.commit().await?;
    Ok(done.rows_affected() == 1)
}
