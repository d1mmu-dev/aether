//! Whether an album has a picture of its own (embedded, or an image next to its files), so lists
//! can leave out a cover address the cover route would answer 404 for (D-385).
//!
//! Every SQL that sends an album's cover id keeps it when
//! `al.image_path IS NOT NULL OR al.art_found IS NOT FALSE`: a stored image, a found picture or
//! an album not looked at yet.

use sqlx::PgPool;
use uuid::Uuid;

/// How many of an album's present tracks the library scan looks at for a picture.
const PROBE_TRACKS: i64 = 5;

/// An album the library scan looks at for a picture: one without a stored image whose picture
/// was not found yet. Paths are relative to the library root, first tracks first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unchecked {
    pub album: Uuid,
    pub paths: Vec<String>,
}

/// Albums with present tracks, no stored image and no picture found so far (never looked at,
/// or looked at and nothing found: a picture added later next to the files is picked up).
pub async fn unchecked(pool: &PgPool) -> sqlx::Result<Vec<Unchecked>> {
    let rows: Vec<(Uuid, Vec<String>)> = sqlx::query_as(
        "SELECT al.id, (array_agg(t.path ORDER BY t.disc, t.track_no, t.path))[1:$1]
         FROM albums al
         JOIN tracks t ON t.album_id = al.id AND t.missing_since IS NULL
         WHERE al.image_path IS NULL AND al.art_found IS NOT TRUE
         GROUP BY al.id
         ORDER BY al.id",
    )
    .bind(PROBE_TRACKS)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(album, paths)| Unchecked { album, paths })
        .collect())
}

/// Records what was found for these albums.
pub async fn record_all(pool: &PgPool, found: &[(Uuid, bool)]) -> sqlx::Result<u64> {
    let (ids, flags): (Vec<Uuid>, Vec<bool>) = found.iter().copied().unzip();
    let done = sqlx::query(
        "UPDATE albums al SET art_found = f.found
         FROM unnest($1::uuid[], $2::bool[]) AS f(id, found)
         WHERE al.id = f.id AND al.art_found IS DISTINCT FROM f.found",
    )
    .bind(&ids)
    .bind(&flags)
    .execute(pool)
    .await?;
    Ok(done.rows_affected())
}

/// Records what the cover route found for one album.
pub async fn record(pool: &PgPool, album: Uuid, found: bool) -> sqlx::Result<u64> {
    record_all(pool, &[(album, found)]).await
}
