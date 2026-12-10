//! Kids profiles (D-246 follow-up, owner decision 2026-12-10): explicit music and explicit
//! podcasts are hidden, and a parent may limit a kids profile to approved artists, albums and
//! playlists (`kids_allowed`; empty means the whole library except explicit music).

use std::collections::HashSet;

use sqlx::{PgConnection, PgPool};
use uuid::Uuid;

/// What a parent approves for a kids profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AllowKind {
    Artist,
    Album,
    Playlist,
}

impl AllowKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Album => "album",
            Self::Playlist => "playlist",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "artist" => Some(Self::Artist),
            "album" => Some(Self::Album),
            "playlist" => Some(Self::Playlist),
            _ => None,
        }
    }
}

/// Stores the file's advisory tag on a track row.
pub async fn set_explicit(
    conn: &mut PgConnection,
    track: Uuid,
    explicit: bool,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE tracks SET explicit = $2 WHERE id = $1 AND explicit IS DISTINCT FROM $2")
        .bind(track)
        .bind(explicit)
        .execute(conn)
        .await?;
    Ok(())
}

/// Up to `limit` present tracks whose advisory tag was never read: id and relative path.
pub async fn unread(pool: &PgPool, limit: i64) -> sqlx::Result<Vec<(Uuid, String)>> {
    sqlx::query_as(
        "SELECT id, path FROM tracks WHERE explicit IS NULL AND missing_since IS NULL LIMIT $1",
    )
    .bind(limit)
    .fetch_all(pool)
    .await
}

/// Records a read for a track that is still at `path` (a file moved meanwhile is read again).
pub async fn store_read(
    pool: &PgPool,
    track: Uuid,
    path: &str,
    explicit: bool,
) -> sqlx::Result<()> {
    sqlx::query("UPDATE tracks SET explicit = $3 WHERE id = $1 AND path = $2")
        .bind(track)
        .bind(path)
        .bind(explicit)
        .execute(pool)
        .await?;
    Ok(())
}

/// Every id a kids profile may not see: tracks, albums, artists, playlists, podcasts and
/// episodes (ids never repeat across those tables). A track is visible when it is not explicit
/// and, while the profile has approvals, it is on an approved album, by an approved album
/// artist or in an approved playlist. Albums and artists without a visible track, non-empty
/// playlists of others without one, and explicit podcasts with their episodes are hidden too.
pub async fn hidden(pool: &PgPool, profile: Uuid) -> sqlx::Result<HashSet<Uuid>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        r#"WITH allow AS (SELECT kind, item_id FROM kids_allowed WHERE profile_id = $1),
           visible AS (
               SELECT t.id, t.album_id, a.artist_id
               FROM tracks t JOIN albums a ON a.id = t.album_id
               WHERE t.explicit IS NOT TRUE
                 AND (NOT EXISTS (SELECT 1 FROM allow)
                      OR a.id IN (SELECT item_id FROM allow WHERE kind = 'album')
                      OR a.artist_id IN (SELECT item_id FROM allow WHERE kind = 'artist')
                      OR t.id IN (SELECT pi.track_id FROM playlist_items pi
                                  JOIN allow ON allow.kind = 'playlist'
                                             AND allow.item_id = pi.playlist_id)))
           SELECT id FROM tracks WHERE id NOT IN (SELECT id FROM visible)
           UNION ALL SELECT id FROM albums WHERE id NOT IN (SELECT album_id FROM visible)
           UNION ALL SELECT id FROM artists WHERE id NOT IN (SELECT artist_id FROM visible)
           UNION ALL SELECT p.id FROM playlists p
               WHERE p.profile_id <> $1
                 AND p.id NOT IN (SELECT item_id FROM allow WHERE kind = 'playlist')
                 AND EXISTS (SELECT 1 FROM playlist_items pi WHERE pi.playlist_id = p.id)
                 AND NOT EXISTS (SELECT 1 FROM playlist_items pi JOIN visible v ON v.id = pi.track_id
                                 WHERE pi.playlist_id = p.id)
           UNION ALL SELECT id FROM podcasts WHERE explicit
           UNION ALL SELECT e.id FROM podcast_episodes e JOIN podcasts p ON p.id = e.podcast_id
               WHERE p.explicit"#,
    )
    .bind(profile)
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().collect())
}

/// One approval with its display name.
#[derive(Debug, Clone, PartialEq, sqlx::FromRow)]
pub struct Allowed {
    pub kind: String,
    pub item_id: Uuid,
    pub name: String,
    /// The album's artist; `None` for artists and playlists.
    pub detail: Option<String>,
}

/// A kids profile's approvals that still exist, by kind and name.
pub async fn allowed(pool: &PgPool, profile: Uuid) -> sqlx::Result<Vec<Allowed>> {
    sqlx::query_as(
        r#"SELECT k.kind, k.item_id,
                  COALESCE(ar.name, al.title, pl.name) AS name,
                  alar.name AS detail
           FROM kids_allowed k
           LEFT JOIN artists ar ON k.kind = 'artist' AND ar.id = k.item_id
           LEFT JOIN albums al ON k.kind = 'album' AND al.id = k.item_id
           LEFT JOIN artists alar ON alar.id = al.artist_id
           LEFT JOIN playlists pl ON k.kind = 'playlist' AND pl.id = k.item_id
           WHERE k.profile_id = $1 AND COALESCE(ar.name, al.title, pl.name) IS NOT NULL
           ORDER BY k.kind, lower(COALESCE(ar.name, al.title, pl.name))"#,
    )
    .bind(profile)
    .fetch_all(pool)
    .await
}

/// Whether `item` of `kind` exists (an approval must name something real).
pub async fn exists(pool: &PgPool, kind: AllowKind, item: Uuid) -> sqlx::Result<bool> {
    let sql = match kind {
        AllowKind::Artist => "SELECT EXISTS (SELECT 1 FROM artists WHERE id = $1)",
        AllowKind::Album => "SELECT EXISTS (SELECT 1 FROM albums WHERE id = $1)",
        AllowKind::Playlist => "SELECT EXISTS (SELECT 1 FROM playlists WHERE id = $1)",
    };
    sqlx::query_scalar(sql).bind(item).fetch_one(pool).await
}

pub async fn allow(pool: &PgPool, profile: Uuid, kind: AllowKind, item: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO kids_allowed (profile_id, kind, item_id) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(profile)
    .bind(kind.as_str())
    .bind(item)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn disallow(
    pool: &PgPool,
    profile: Uuid,
    kind: AllowKind,
    item: Uuid,
) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM kids_allowed WHERE profile_id = $1 AND kind = $2 AND item_id = $3")
        .bind(profile)
        .bind(kind.as_str())
        .bind(item)
        .execute(pool)
        .await?;
    Ok(())
}
