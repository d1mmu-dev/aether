//! Subsonic stars: one row per (user, target), the target an album or an artist (spec §7.3).
//! A starred song is a song in the profile's favourites playlist, the one the web heart fills
//! (D-400), so both clients show the same list. Stars of a missing target stay; lists hide them
//! until the purge deletes the target and the foreign keys cascade.

use aether_core::profile::ProfileId;
use sqlx::PgPool;
use uuid::Uuid;

/// What a star or a rating points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StarKind {
    Track,
    Album,
    Artist,
}

impl StarKind {
    /// The target column of `stars` and `ratings`. Fixed strings, safe to put in SQL.
    pub(crate) fn column(self) -> &'static str {
        match self {
            StarKind::Track => "track_id",
            StarKind::Album => "album_id",
            StarKind::Artist => "artist_id",
        }
    }

    fn table(self) -> &'static str {
        match self {
            StarKind::Track => "tracks",
            StarKind::Album => "albums",
            StarKind::Artist => "artists",
        }
    }

    /// SQL that is true for a row `{alias}` of the target table that is visible: a track that
    /// is present, or an album or artist with at least one present track.
    fn present(self, alias: &str) -> String {
        match self {
            StarKind::Track => format!("{alias}.missing_since IS NULL"),
            StarKind::Album => format!(
                "EXISTS (SELECT 1 FROM tracks pt WHERE pt.album_id = {alias}.id AND pt.missing_since IS NULL)"
            ),
            StarKind::Artist => format!(
                "EXISTS (SELECT 1 FROM albums pal JOIN tracks pt ON pt.album_id = pal.id AND pt.missing_since IS NULL
                         WHERE pal.artist_id = {alias}.id)"
            ),
        }
    }
}

/// Whether the target row exists at all (a missing track still does).
pub(crate) async fn target_exists(pool: &PgPool, kind: StarKind, id: Uuid) -> sqlx::Result<bool> {
    sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT 1 FROM {} WHERE id = $1)",
        kind.table()
    ))
    .bind(id)
    .fetch_one(pool)
    .await
}

/// Stars the target for the user. `false` when the target does not exist. Starring twice keeps
/// the first star (and its time).
pub async fn set(
    pool: &PgPool,
    profile: ProfileId,
    kind: StarKind,
    id: Uuid,
) -> sqlx::Result<bool> {
    if kind == StarKind::Track {
        return favour(pool, profile, id).await;
    }
    let sql = format!(
        "INSERT INTO stars (id, profile_id, {col})
         SELECT $1, $2, $3 WHERE EXISTS (SELECT 1 FROM {table} WHERE id = $3)
         ON CONFLICT DO NOTHING",
        col = kind.column(),
        table = kind.table()
    );
    let inserted = match sqlx::query(&sql)
        .bind(Uuid::now_v7())
        .bind(profile)
        .bind(id)
        .execute(pool)
        .await
    {
        Ok(done) => done.rows_affected(),
        // The target was purged between the check and the insert.
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("23503") => {
            return Ok(false);
        }
        Err(e) => return Err(e),
    };
    if inserted > 0 {
        return Ok(true);
    }
    // Nothing inserted: either it was already starred or the target is unknown.
    target_exists(pool, kind, id).await
}

pub async fn clear(
    pool: &PgPool,
    profile: ProfileId,
    kind: StarKind,
    id: Uuid,
) -> sqlx::Result<()> {
    if kind == StarKind::Track {
        if let Some(list) = favourites_of(pool, profile).await? {
            crate::playlists::remove_tracks(pool, list, &[id]).await?;
        }
        return Ok(());
    }
    let sql = format!(
        "DELETE FROM stars WHERE profile_id = $1 AND {} = $2",
        kind.column()
    );
    sqlx::query(&sql)
        .bind(profile)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// The user's starred targets of one kind, newest star first. Targets with no present track are
/// left out.
pub async fn list_for_user(
    pool: &PgPool,
    profile: ProfileId,
    kind: StarKind,
) -> sqlx::Result<Vec<Uuid>> {
    if kind == StarKind::Track {
        return sqlx::query_scalar(
            "SELECT pi.track_id FROM playlist_items pi
               JOIN playlists p ON p.id = pi.playlist_id AND p.profile_id = $1 AND p.is_favorites
               JOIN tracks t ON t.id = pi.track_id AND t.missing_since IS NULL
              ORDER BY pi.added_at DESC, pi.sort DESC",
        )
        .bind(profile)
        .fetch_all(pool)
        .await;
    }
    let sql = format!(
        "SELECT s.{col} FROM stars s JOIN {table} x ON x.id = s.{col}
         WHERE s.profile_id = $1 AND s.{col} IS NOT NULL AND {present}
         ORDER BY s.starred_at DESC, s.id DESC",
        col = kind.column(),
        table = kind.table(),
        present = kind.present("x")
    );
    sqlx::query_scalar(&sql).bind(profile).fetch_all(pool).await
}

/// Adds a song to the profile's favourites (created on first use), at the end like the heart.
/// `false` when the track does not exist. A track flagged missing exists but is not added, as
/// playlists refuse missing tracks.
async fn favour(pool: &PgPool, profile: ProfileId, track: Uuid) -> sqlx::Result<bool> {
    if !target_exists(pool, StarKind::Track, track).await? {
        return Ok(false);
    }
    let list = crate::playlists::favorites(pool, profile).await?;
    crate::playlists::add_tracks(pool, list, &[track]).await?;
    Ok(true)
}

/// The profile's favourites playlist, if it has one. Unlike `playlists::favorites`, creates nothing.
pub async fn favourites_of(pool: &PgPool, profile: ProfileId) -> sqlx::Result<Option<Uuid>> {
    sqlx::query_scalar("SELECT id FROM playlists WHERE profile_id = $1 AND is_favorites")
        .bind(profile)
        .fetch_optional(pool)
        .await
}
