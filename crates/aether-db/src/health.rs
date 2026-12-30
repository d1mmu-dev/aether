//! Library health (M15 S4, D-417): how many albums lack a cover, lyrics or a MusicBrainz release,
//! how many songs went missing or could not be read, and the lists behind those numbers. Read
//! from what the scanner, the cover probe (`albums.art_found`, D-385), the lyrics store and
//! identification already recorded; nothing is detected anew here.
//!
//! An album counts when it has at least one present song. "No cover": no stored image and the
//! scan looked and found none in the files (`art_found = false`; not looked at yet counts as
//! present, as everywhere else). "No lyrics": a present song without stored text (an LRCLIB
//! "none" row is no text). "No MBID": no release MBID.

use sqlx::PgPool;
use uuid::Uuid;

/// The album issues a list can be asked for, plus missing songs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issue {
    NoCover,
    NoLyrics,
    NoMbid,
    Missing,
}

impl Issue {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "noCover" => Self::NoCover,
            "noLyrics" => Self::NoLyrics,
            "noMbid" => Self::NoMbid,
            "missing" => Self::Missing,
            _ => return None,
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::NoCover => "noCover",
            Self::NoLyrics => "noLyrics",
            Self::NoMbid => "noMbid",
            Self::Missing => "missing",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Counts {
    pub albums: i64,
    pub tracks: i64,
    pub tracks_with_lyrics: i64,
    pub no_cover: i64,
    pub no_lyrics: i64,
    pub no_mbid: i64,
    pub missing: i64,
    pub unreadable: i64,
}

/// Present songs per album and how many of them have stored lyrics.
const PER_ALBUM: &str = "WITH per AS (
    SELECT t.album_id, count(*) AS songs,
           count(l.track_id) AS lyr,
           array_agg(t.id ORDER BY t.disc, t.track_no, t.path) FILTER (WHERE l.track_id IS NULL) AS bare
    FROM tracks t
    LEFT JOIN track_lyrics l ON l.track_id = t.id
         AND (l.plain_lyrics IS NOT NULL OR l.synced_lyrics IS NOT NULL)
    WHERE t.missing_since IS NULL
    GROUP BY t.album_id)";

pub async fn counts(pool: &PgPool) -> sqlx::Result<Counts> {
    sqlx::query_as(&format!(
        "{PER_ALBUM}
         SELECT count(*) AS albums,
                coalesce(sum(per.songs), 0)::bigint AS tracks,
                coalesce(sum(per.lyr), 0)::bigint AS tracks_with_lyrics,
                count(*) FILTER (WHERE al.image_path IS NULL AND al.art_found IS FALSE) AS no_cover,
                count(*) FILTER (WHERE per.lyr < per.songs) AS no_lyrics,
                count(*) FILTER (WHERE al.release_mbid IS NULL) AS no_mbid,
                (SELECT count(*) FROM tracks WHERE missing_since IS NOT NULL) AS missing,
                (SELECT count(*) FROM unreadable_files) AS unreadable
         FROM per JOIN albums al ON al.id = per.album_id"
    ))
    .fetch_one(pool)
    .await
}

/// One album with an issue, or (for [`Issue::Missing`]) one missing song and its album.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct Item {
    pub album_id: Uuid,
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    /// Present songs (album issues) or 0.
    pub tracks: i64,
    pub with_lyrics: i64,
    /// Present songs without stored lyrics, in album order.
    pub without_lyrics: Vec<Uuid>,
    /// The missing song (only [`Issue::Missing`]).
    pub track_id: Option<Uuid>,
    pub track: Option<String>,
    pub path: Option<String>,
    pub total: i64,
}

/// A page of `issue`, by artist name, album title (missing songs: by path), and the total.
pub async fn list(
    pool: &PgPool,
    issue: Issue,
    offset: i64,
    limit: i64,
) -> sqlx::Result<(i64, Vec<Item>)> {
    let rows: Vec<Item> = if issue == Issue::Missing {
        sqlx::query_as(
            "SELECT al.id AS album_id, al.title, ar.name AS artist, al.year,
                    0::bigint AS tracks, 0::bigint AS with_lyrics, '{}'::uuid[] AS without_lyrics,
                    t.id AS track_id, t.title AS track, t.path, count(*) OVER () AS total
             FROM tracks t
             JOIN albums al ON al.id = t.album_id
             JOIN artists ar ON ar.id = al.artist_id
             WHERE t.missing_since IS NOT NULL
             ORDER BY t.path, t.id
             OFFSET $1 LIMIT $2",
        )
        .bind(offset)
        .bind(limit)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as(&format!(
            "{PER_ALBUM}
             SELECT al.id AS album_id, al.title, ar.name AS artist, al.year,
                    per.songs AS tracks, per.lyr AS with_lyrics,
                    coalesce(per.bare, '{{}}') AS without_lyrics,
                    NULL::uuid AS track_id, NULL::text AS track, NULL::text AS path,
                    count(*) OVER () AS total
             FROM per
             JOIN albums al ON al.id = per.album_id
             JOIN artists ar ON ar.id = al.artist_id
             WHERE CASE $1
                 WHEN 'noCover' THEN al.image_path IS NULL AND al.art_found IS FALSE
                 WHEN 'noLyrics' THEN per.lyr < per.songs
                 ELSE al.release_mbid IS NULL
             END
             ORDER BY lower(ar.name), lower(al.title), al.id
             OFFSET $2 LIMIT $3"
        ))
        .bind(issue.id())
        .bind(offset)
        .bind(limit)
        .fetch_all(pool)
        .await?
    };
    // A page past the end has no row to carry the total.
    let total = match rows.first() {
        Some(r) => r.total,
        None if offset == 0 => 0,
        None => {
            let c = counts(pool).await?;
            match issue {
                Issue::NoCover => c.no_cover,
                Issue::NoLyrics => c.no_lyrics,
                Issue::NoMbid => c.no_mbid,
                Issue::Missing => c.missing,
            }
        }
    };
    Ok((total, rows))
}

/// "Fetch the cover": the album's artist goes back to enrichment, whose run fills its albums'
/// missing covers (`aether_ident::album_covers`). A `completed` artist is reopened with a fresh
/// cover-retry budget; one already waiting or running counts as queued. `None` for no such album;
/// `Some(false)` when enrichment will not take the artist now (failed, unresolvable, Various
/// Artists).
pub async fn queue_cover(pool: &PgPool, album: Uuid) -> sqlx::Result<Option<bool>> {
    let row: Option<(Uuid, String, String)> = sqlx::query_as(
        "SELECT ar.id, ar.enrichment_status, ar.name_key
         FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = $1",
    )
    .bind(album)
    .fetch_optional(pool)
    .await?;
    let Some((artist, status, key)) = row else {
        return Ok(None);
    };
    if key == "various artists" {
        return Ok(Some(false));
    }
    Ok(Some(match status.as_str() {
        "pending" | "enriching" => true,
        "completed" => crate::identity::reopen_completed_artist(pool, artist).await?,
        _ => false,
    }))
}
