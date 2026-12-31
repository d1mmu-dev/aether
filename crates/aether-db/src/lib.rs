//! Postgres access: migrations and one query module per domain.

use sqlx::postgres::PgPoolOptions;

pub use sqlx::{PgConnection, PgPool};

pub mod acoustid_replies;
pub mod album_art;
pub mod album_votes;
pub mod analysis;
pub mod analysis_claim;
pub mod api_keys;
pub mod attention;
pub mod auth_sessions;
pub mod autotag;
pub mod bookmarks;
pub mod browse;
pub mod discography;
pub mod duplicates;
pub mod enrichment;
pub mod equalizer;
pub mod exclusions;
pub mod genres;
pub mod health;
pub mod http_cache;
pub mod identity;
pub mod kids;
pub mod library;
pub mod lyrics;
pub mod mixes;
pub mod ml;
pub mod notifications;
pub mod organizer;
pub mod playback;
pub mod playlists;
pub mod plays;
pub mod podcasts;
pub mod profiles;
pub mod radio;
pub mod ratings;
pub mod recommendations;
pub mod releases;
pub mod removal_log;
pub mod search;
pub mod settings;
pub mod settings_kv;
pub mod slskd_downloads;
pub mod stages;
pub mod stars;
pub mod subsonic;
pub mod tracklist;
pub mod two_factor;
pub mod unreadable;
pub mod update_check;
pub mod user_settings;
pub mod users;
pub mod vibe;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// The application pool (audit D-3): a request waits at most 10 s for a connection, and no
/// statement runs longer than 60 s unless its transaction raises the limit with `SET LOCAL`
/// (the vibe, library and rerun transactions do). A transaction left idle for 5 min is ended.
/// JIT is off (D-409).
pub async fn connect(url: &str) -> sqlx::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(std::time::Duration::from_secs(10))
        .idle_timeout(std::time::Duration::from_secs(300))
        .after_connect(|conn, _| {
            Box::pin(async move {
                sqlx::query("SET statement_timeout = '60s'")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SET idle_in_transaction_session_timeout = '5min'")
                    .execute(&mut *conn)
                    .await?;
                // D-409: LLVM JIT costs each connection ~40 MB and makes this library's
                // queries slower (the matching-state check: ~360 ms with it, ~35 ms without).
                sqlx::query("SET jit = off").execute(&mut *conn).await?;
                Ok(())
            })
        })
        .connect(url)
        .await
}

/// Runs pending migrations on a connection of their own, outside the pool's statement limit:
/// an index build on a large library may take minutes.
pub async fn migrate(url: &str) -> Result<(), sqlx::migrate::MigrateError> {
    use sqlx::Connection;
    let mut conn = sqlx::PgConnection::connect(url).await?;
    MIGRATOR.run(&mut conn).await?;
    conn.close().await?;
    Ok(())
}

/// Postgres answered `deadlock_detected` (40P01) or `serialization_failure` (40001): this
/// transaction was the victim and rolled back, and running it again is expected to work.
pub fn is_retryable_conflict(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|e| e.code())
        .is_some_and(|code| code == "40P01" || code == "40001")
}

/// Runs `op` (a whole transaction: begin to commit), and once more if it lost a deadlock or
/// serialization conflict, so a victim does not drop its work. Any other error, or a second
/// conflict, is returned as is.
pub async fn retry_once_on_conflict<T, F, Fut>(mut op: F) -> sqlx::Result<T>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = sqlx::Result<T>>,
{
    match op().await {
        Err(e) if is_retryable_conflict(&e) => op().await,
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::cell::Cell;
    use std::fmt;

    use super::*;

    #[derive(Debug)]
    struct FakeDbError(&'static str);

    impl fmt::Display for FakeDbError {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            write!(f, "fake {}", self.0)
        }
    }

    impl std::error::Error for FakeDbError {}

    impl sqlx::error::DatabaseError for FakeDbError {
        fn message(&self) -> &str {
            "fake"
        }
        fn code(&self) -> Option<Cow<'_, str>> {
            Some(Cow::Borrowed(self.0))
        }
        fn as_error(&self) -> &(dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn as_error_mut(&mut self) -> &mut (dyn std::error::Error + Send + Sync + 'static) {
            self
        }
        fn into_error(self: Box<Self>) -> Box<dyn std::error::Error + Send + Sync + 'static> {
            self
        }
        fn kind(&self) -> sqlx::error::ErrorKind {
            sqlx::error::ErrorKind::Other
        }
    }

    fn db_error(code: &'static str) -> sqlx::Error {
        sqlx::Error::Database(Box::new(FakeDbError(code)))
    }

    #[test]
    fn only_deadlock_and_serialization_are_retryable() {
        assert!(is_retryable_conflict(&db_error("40P01")));
        assert!(is_retryable_conflict(&db_error("40001")));
        assert!(!is_retryable_conflict(&db_error("23505")));
        assert!(!is_retryable_conflict(&sqlx::Error::PoolTimedOut));
    }

    #[tokio::test]
    async fn conflict_is_retried_once_then_succeeds() {
        let calls = Cell::new(0);
        let r = retry_once_on_conflict(|| async {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err(db_error("40P01"))
            } else {
                Ok(7)
            }
        })
        .await;
        assert_eq!(r.unwrap(), 7);
        assert_eq!(calls.get(), 2);
    }

    #[tokio::test]
    async fn a_second_conflict_is_returned() {
        let calls = Cell::new(0);
        let r: sqlx::Result<()> = retry_once_on_conflict(|| async {
            calls.set(calls.get() + 1);
            Err(db_error("40001"))
        })
        .await;
        assert!(r.is_err_and(|e| is_retryable_conflict(&e)));
        assert_eq!(calls.get(), 2);
    }

    #[tokio::test]
    async fn other_errors_are_not_retried() {
        let calls = Cell::new(0);
        let r: sqlx::Result<()> = retry_once_on_conflict(|| async {
            calls.set(calls.get() + 1);
            Err(db_error("23505"))
        })
        .await;
        assert!(r.is_err());
        assert_eq!(calls.get(), 1);
    }
}

pub mod stats;
