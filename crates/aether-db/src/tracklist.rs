//! An album's MusicBrainz tracklist (D-402), stored by the tracklist pass so the album page can
//! show the tracks the library lacks without asking MusicBrainz.

use sqlx::PgPool;
use uuid::Uuid;

/// One track of the stored tracklist.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Entry {
    /// The medium's position (1-based).
    pub disc: i32,
    /// The track's position on its medium (1-based).
    pub number: i32,
    pub title: String,
    pub length_secs: Option<i32>,
    pub recording_mbid: Option<Uuid>,
}

/// An album the pass asks about.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Due {
    pub id: Uuid,
    pub title: String,
    pub artist_id: Uuid,
    pub release_mbid: Option<Uuid>,
    pub release_group_mbid: Option<Uuid>,
}

impl Due {
    /// What the answer is stored for: the album's own release, else release group, MBID.
    pub fn source(&self) -> Option<Uuid> {
        self.release_mbid.or(self.release_group_mbid)
    }
}

/// How long a claim holds an album.
const CLAIM: &str = "10 minutes";
/// How long an album waits after MusicBrainz did not answer.
const RETRY: &str = "10 minutes";
/// How old an answer gets before it is asked again.
const REFRESH: &str = "90 days";

/// Claims up to `n` albums with a present track and something to ask by (their own release or
/// release group MBID, or an artist whose discography was answered), never answered, answered for
/// another MBID or older than [`REFRESH`], not waiting; the albums with the fewest present tracks
/// first (the likeliest to lack some). The claim is a lease until [`save`] or [`unanswered`].
pub async fn claim(pool: &PgPool, n: i64) -> sqlx::Result<Vec<Due>> {
    sqlx::query_as(&format!(
        "WITH due AS (
             SELECT al.id FROM albums al JOIN artists ar ON ar.id = al.artist_id
             WHERE (al.release_mbid IS NOT NULL OR al.release_group_mbid IS NOT NULL
                    OR ar.discography_checked_at IS NOT NULL)
               AND (al.tracklist_checked_at IS NULL
                    OR al.tracklist_source IS DISTINCT FROM
                       coalesce(al.release_mbid, al.release_group_mbid)
                    OR al.tracklist_checked_at < now() - interval '{REFRESH}')
               AND (al.tracklist_retry_at IS NULL OR al.tracklist_retry_at <= now())
               AND EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.missing_since IS NULL)
             ORDER BY al.tracklist_checked_at NULLS FIRST,
                      (SELECT count(*) FROM tracks t
                       WHERE t.album_id = al.id AND t.missing_since IS NULL),
                      al.id
             LIMIT $1
             FOR NO KEY UPDATE OF al SKIP LOCKED)
         UPDATE albums al SET tracklist_retry_at = now() + interval '{CLAIM}'
         FROM due WHERE al.id = due.id
         RETURNING al.id, al.title, al.artist_id, al.release_mbid, al.release_group_mbid"
    ))
    .bind(n)
    .fetch_all(pool)
    .await
}

/// Replaces the album's stored tracklist with MusicBrainz's answer for `source` (the album's own
/// MBID at claim time, [`Due::source`]). Nothing is written when that MBID changed meanwhile.
/// Returns whether it was written.
pub async fn save(
    pool: &PgPool,
    id: Uuid,
    source: Option<Uuid>,
    entries: &[Entry],
) -> sqlx::Result<bool> {
    let mut tx = pool.begin().await?;
    let current = sqlx::query(
        "UPDATE albums SET tracklist_checked_at = now(), tracklist_source = $2,
                           tracklist_retry_at = NULL
         WHERE id = $1 AND coalesce(release_mbid, release_group_mbid) IS NOT DISTINCT FROM $2",
    )
    .bind(id)
    .bind(source)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        == 1;
    if !current {
        return Ok(false);
    }
    sqlx::query("DELETE FROM album_tracklist WHERE album_id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for e in entries {
        sqlx::query(
            "INSERT INTO album_tracklist (album_id, disc, number, title, length_secs, recording_mbid)
             VALUES ($1, $2, $3, $4, $5, $6) ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(e.disc)
        .bind(e.number)
        .bind(&e.title)
        .bind(e.length_secs)
        .bind(e.recording_mbid)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// MusicBrainz did not answer: the album is asked again after [`RETRY`].
pub async fn unanswered(pool: &PgPool, id: Uuid) -> sqlx::Result<()> {
    sqlx::query(&format!(
        "UPDATE albums SET tracklist_retry_at = now() + interval '{RETRY}' WHERE id = $1"
    ))
    .bind(id)
    .execute(pool)
    .await?;
    Ok(())
}

/// The album's stored tracklist by disc and number; none while it is for another MBID.
pub async fn of_album(pool: &PgPool, id: Uuid) -> sqlx::Result<Vec<Entry>> {
    sqlx::query_as(
        "SELECT l.disc, l.number, l.title, l.length_secs, l.recording_mbid
         FROM album_tracklist l JOIN albums al ON al.id = l.album_id
         WHERE l.album_id = $1
           AND al.tracklist_source IS NOT DISTINCT FROM coalesce(al.release_mbid, al.release_group_mbid)
         ORDER BY l.disc, l.number",
    )
    .bind(id)
    .fetch_all(pool)
    .await
}
