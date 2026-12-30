//! An artist's MusicBrainz albums and EPs (D-399), stored by the discography pass so the
//! artist page can list the ones the library lacks without asking MusicBrainz.

use sqlx::PgPool;
use uuid::Uuid;

use crate::identity::VARIOUS_ARTISTS_KEY;

/// One stored album or EP.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Entry {
    pub release_group_mbid: Uuid,
    pub title: String,
    /// `Album` or `EP`.
    pub primary_type: String,
    /// `YYYY`, `YYYY-MM` or `YYYY-MM-DD`, as MusicBrainz has it.
    pub first_release_date: Option<String>,
}

/// An artist the pass asks about.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Due {
    pub id: Uuid,
    pub mbid: Uuid,
}

/// How long a claim holds an artist (a crashed pass's artists are asked again after it).
const CLAIM: &str = "10 minutes";
/// How long an artist waits after MusicBrainz did not answer.
const RETRY: &str = "10 minutes";
/// How old an answer gets before it is asked again: new releases appear.
const REFRESH: &str = "30 days";

/// Claims up to `n` artists with an MBID and a present track whose discography was never
/// answered, was answered for another MBID, or is older than [`REFRESH`], Various Artists aside, not waiting; the artists with
/// the most present tracks first. The claim is a lease until [`save`] or [`unanswered`].
pub async fn claim(pool: &PgPool, n: i64) -> sqlx::Result<Vec<Due>> {
    sqlx::query_as(&format!(
        "WITH due AS (
             SELECT a.id FROM artists a
             WHERE a.name_key <> $2 AND a.mbid IS NOT NULL
               AND (a.discography_checked_at IS NULL
                    OR a.discography_mbid IS DISTINCT FROM a.mbid
                    OR a.discography_checked_at < now() - interval '{REFRESH}')
               AND (a.discography_retry_at IS NULL OR a.discography_retry_at <= now())
               AND EXISTS (SELECT 1 FROM albums al JOIN tracks t ON t.album_id = al.id
                           WHERE al.artist_id = a.id AND t.missing_since IS NULL)
             ORDER BY a.discography_checked_at NULLS FIRST,
                      (SELECT count(*) FROM albums al JOIN tracks t ON t.album_id = al.id
                       WHERE al.artist_id = a.id AND t.missing_since IS NULL) DESC,
                      a.id
             LIMIT $1
             FOR NO KEY UPDATE OF a SKIP LOCKED)
         UPDATE artists a SET discography_retry_at = now() + interval '{CLAIM}'
         FROM due WHERE a.id = due.id
         RETURNING a.id, a.mbid"
    ))
    .bind(n)
    .bind(VARIOUS_ARTISTS_KEY)
    .fetch_all(pool)
    .await
}

/// Replaces the artist's stored discography with MusicBrainz's answer for `mbid` (none when
/// MusicBrainz has no albums). Nothing is written when the artist's MBID changed meanwhile.
/// Returns whether it was written.
pub async fn save(pool: &PgPool, id: Uuid, mbid: Uuid, entries: &[Entry]) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let current = sqlx::query(
        "UPDATE artists SET discography_checked_at = now(), discography_mbid = mbid,
                            discography_retry_at = NULL
         WHERE id = $1 AND mbid = $2",
    )
    .bind(id)
    .bind(mbid)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !current {
        return Ok(false);
    }
    sqlx::query("DELETE FROM artist_discography WHERE artist_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for e in entries {
        sqlx::query(
            "INSERT INTO artist_discography
                 (artist_id, release_group_mbid, title, primary_type, first_release_date)
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(e.release_group_mbid)
        .bind(&e.title)
        .bind(&e.primary_type)
        .bind(&e.first_release_date)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// MusicBrainz did not answer: the artist is asked again after [`RETRY`].
pub async fn unanswered(pool: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query(&format!(
        "UPDATE artists SET discography_retry_at = now() + interval '{RETRY}' WHERE id = $1"
    ))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The artist's stored albums and EPs, newest first, then title; none while the stored answer
/// is for another MBID than the artist's.
pub async fn of_artist(pool: &PgPool, id: Uuid) -> sqlx::Result<Vec<Entry>> {
    sqlx::query_as(
        "SELECT d.release_group_mbid, d.title, d.primary_type, d.first_release_date
         FROM artist_discography d JOIN artists a ON a.id = d.artist_id
         WHERE d.artist_id = $1 AND a.discography_mbid = a.mbid
         ORDER BY d.first_release_date DESC NULLS LAST, d.title",
    )
    .bind(id)
    .fetch_all(pool)
    .await
}
