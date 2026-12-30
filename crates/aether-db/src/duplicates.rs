//! Duplicate songs and albums (M15 S3, D-416), computed on request; nothing is stored.
//!
//! Songs: the same recording id, else the same normalized artist and title with lengths within
//! [`SECONDS`] of the next one (a chain: 200, 203 and 206 s are one group). A copy without a recording
//! id joins the recording of its name group when that group has exactly one (a transcode that lost
//! its MusicBrainz tags). Albums: copies are an album row's songs per folder (a `CD1`/`Disc 2`
//! subfolder counts as its parent), grouped by release group id, else release id, else normalized
//! album artist and title (lent the release group of that name when it has exactly one), when a key
//! has more than one copy. Normalized: NFKC, lower case, a trailing `( … remaster … )` note dropped,
//! punctuation and whitespace collapsed to one space.
//!
//! Each group lists its copies best first ([`rank_tracks`], [`rank_albums`]); the first is the one
//! to keep. Missing songs are left out.

use std::cmp::Reverse;

use serde::Deserialize;
use sqlx::types::Json;
use uuid::Uuid;

use crate::PgPool;

/// Songs whose lengths differ by more than this are not copies of each other.
pub const SECONDS: i32 = 3;

/// Codecs (as the scanner names them) that keep every sample.
const LOSSLESS: &[&str] = &["flac", "alac", "wav", "aiff", "ape", "wavpack", "tta"];

pub fn lossless(codec: &str) -> bool {
    LOSSLESS.contains(&codec)
}

/// The SQL that normalizes the text expression `col` (see the module docs).
fn norm(col: &str) -> String {
    format!(
        r"btrim(regexp_replace(regexp_replace(lower(normalize({col}, NFKC)),
            '\s*[([][^])]*remaster[^])]*[])]\s*$', ''), '[[:space:][:punct:]]+', ' ', 'g'))"
    )
}

/// One page of groups and how many groups there are in all.
#[derive(Debug, Clone, PartialEq)]
pub struct Page<T> {
    pub total: i64,
    pub groups: Vec<Group<T>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Group<T> {
    /// What the copies share: `recording`/`name` for songs, `releaseGroup`/`release`/`name` for albums.
    pub matched: &'static str,
    /// Best first: the first is the copy to keep.
    pub members: Vec<T>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TrackCopy {
    g: i64,
    k: String,
    pub id: Uuid,
    pub title: String,
    pub artist: String,
    pub album_id: Uuid,
    pub album_title: String,
    pub path: String,
    pub codec: String,
    pub bitrate: Option<i32>,
    pub duration_secs: i32,
    pub plays: i64,
    pub added_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct AlbumCopy {
    g: i64,
    k: String,
    pub album_id: Uuid,
    pub title: String,
    pub artist: String,
    pub year: Option<i32>,
    /// The folder of this copy's songs, library-relative (`""` at the root).
    pub folder: String,
    /// The album row has no other copy: deleting the album deletes exactly this copy.
    pub whole: bool,
    pub track_ids: Vec<Uuid>,
    pub codecs: Vec<String>,
    pub bitrate: Option<i32>,
    pub duration_secs: i64,
    pub plays: i64,
    pub added_ms: i64,
}

impl AlbumCopy {
    /// The copy's id: the album's when it is the whole album, else its first song's.
    pub fn id(&self) -> Uuid {
        if self.whole {
            self.album_id
        } else {
            self.track_ids.first().copied().unwrap_or(self.album_id)
        }
    }

    pub fn lossless(&self) -> bool {
        !self.codecs.is_empty() && self.codecs.iter().all(|c| lossless(c))
    }
}

/// Best first: lossless, then the higher bit rate, more plays, added earlier (then the id, so the
/// order is stable).
pub fn rank_tracks(members: &mut [TrackCopy]) {
    members.sort_by_key(|t| {
        (
            Reverse(lossless(&t.codec)),
            Reverse(t.bitrate.unwrap_or(0)),
            Reverse(t.plays),
            t.added_ms,
            t.id,
        )
    });
}

/// Best first: more songs, then as [`rank_tracks`].
pub fn rank_albums(members: &mut [AlbumCopy]) {
    members.sort_by_key(|a| {
        (
            Reverse(a.track_ids.len()),
            Reverse(a.lossless()),
            Reverse(a.bitrate.unwrap_or(0)),
            Reverse(a.plays),
            a.added_ms,
            a.id(),
        )
    });
}

fn matched(k: &str) -> &'static str {
    match k {
        "m" => "recording",
        "g" => "releaseGroup",
        "r" => "release",
        _ => "name",
    }
}

/// Splits the members (ordered by group) into groups and ranks each.
fn grouped<T>(
    members: Vec<T>,
    key: impl Fn(&T) -> (i64, &str),
    rank: fn(&mut [T]),
) -> Vec<Group<T>> {
    let mut groups: Vec<(i64, Group<T>)> = Vec::new();
    for m in members {
        let (g, k) = key(&m);
        let k = matched(k);
        match groups.last_mut() {
            Some((last, group)) if *last == g => group.members.push(m),
            _ => groups.push((
                g,
                Group {
                    matched: k,
                    members: vec![m],
                },
            )),
        }
    }
    groups
        .into_iter()
        .map(|(_, mut g)| {
            rank(&mut g.members);
            g
        })
        .collect()
}

/// Groups of duplicate songs, `limit` from `offset`, ordered by artist and title.
pub async fn tracks(pool: &PgPool, offset: i64, limit: i64) -> sqlx::Result<Page<TrackCopy>> {
    let (na, nt) = (norm("t.artist_name"), norm("t.title"));
    let sql = format!(
        "WITH base AS (
            SELECT t.id, t.duration_secs, t.recording_mbid,
                   n.a || '|' || n.t AS name,
                   n.a || ' ' || n.t AS sort,
                   n.t AS nt
            FROM tracks t
            -- OFFSET 0 keeps each normalization computed once per row.
            CROSS JOIN LATERAL (SELECT {na} AS a, {nt} AS t OFFSET 0) n
            WHERE t.missing_since IS NULL
        ), breaks AS (
            SELECT id, name, duration_secs,
                   CASE WHEN duration_secs - lag(duration_secs) OVER w > {SECONDS}
                        THEN 1 ELSE 0 END AS brk
            FROM base
            WHERE nt <> ''
            WINDOW w AS (PARTITION BY name ORDER BY duration_secs, id)
        ), clustered AS (
            SELECT id,
                   name || '|' || sum(brk) OVER (PARTITION BY name ORDER BY duration_secs, id)
                       AS cluster
            FROM breaks
        ), cluster_ids AS (
            -- A name cluster with exactly one recording id lends it to its copies without one.
            SELECT c.cluster, min(b.recording_mbid::text) AS mbid
            FROM clustered c JOIN base b USING (id)
            GROUP BY c.cluster
            HAVING count(DISTINCT b.recording_mbid) = 1
        ), keyed AS (
            SELECT b.id, b.sort,
                   COALESCE('m:' || COALESCE(b.recording_mbid::text, ci.mbid), 'n:' || c.cluster)
                       AS key
            FROM base b
            LEFT JOIN clustered c USING (id)
            LEFT JOIN cluster_ids ci ON ci.cluster = c.cluster
            WHERE b.recording_mbid IS NOT NULL OR c.cluster IS NOT NULL
        ), groups AS (
            SELECT key, min(sort) AS sort FROM keyed GROUP BY key HAVING count(*) > 1
        ), paged AS (
            SELECT key, row_number() OVER (ORDER BY sort, key) AS g
            FROM groups ORDER BY sort, key OFFSET $1 LIMIT $2
        )
        SELECT (SELECT count(*) FROM groups),
               COALESCE((
                   SELECT jsonb_agg(jsonb_build_object(
                       'g', p.g, 'k', left(p.key, 1), 'id', t.id, 'title', t.title,
                       'artist', t.artist_name, 'album_id', t.album_id, 'album_title', al.title,
                       'path', t.path, 'codec', t.codec, 'bitrate', t.bitrate,
                       'duration_secs', t.duration_secs, 'plays', pl.n,
                       'added_ms', (extract(epoch FROM t.created_at) * 1000)::bigint)
                       ORDER BY p.g)
                   FROM paged p
                   JOIN keyed k ON k.key = p.key
                   JOIN tracks t ON t.id = k.id
                   JOIN albums al ON al.id = t.album_id
                   CROSS JOIN LATERAL (SELECT count(*) AS n FROM plays WHERE track_id = t.id) pl
               ), '[]'::jsonb)"
    );
    let (total, Json(members)): (i64, Json<Vec<TrackCopy>>) = sqlx::query_as(&sql)
        .bind(offset)
        .bind(limit)
        .fetch_one(pool)
        .await?;
    Ok(Page {
        total,
        groups: grouped(members, |m| (m.g, m.k.as_str()), rank_tracks),
    })
}

/// Groups of duplicate albums (copies per folder), `limit` from `offset`, ordered by album artist
/// and title.
pub async fn albums(pool: &PgPool, offset: i64, limit: i64) -> sqlx::Result<Page<AlbumCopy>> {
    let (nar, ntitle) = (norm("ar.name"), norm("al.title"));
    let sql = format!(
        r"WITH units AS (
            SELECT t.album_id,
                   regexp_replace(
                       CASE WHEN strpos(t.path, '/') > 0
                            THEN regexp_replace(t.path, '/[^/]*$', '') ELSE '' END,
                       '/(cd|dis[ck])[ _.-]*[0-9]+$', '', 'i') AS folder,
                   array_agg(t.id ORDER BY t.disc, t.track_no, t.path) AS track_ids,
                   array_agg(DISTINCT t.codec) AS codecs,
                   round(avg(t.bitrate))::int AS bitrate,
                   sum(t.duration_secs)::bigint AS duration_secs,
                   min(t.created_at) AS added
            FROM tracks t
            WHERE t.missing_since IS NULL
            GROUP BY 1, 2
        ), named AS (
            SELECT u.*, al.title, ar.name AS artist, al.year,
                   al.release_group_mbid AS rg, al.release_mbid AS rel,
                   {nar} || '|' || {ntitle} AS name,
                   {nar} || ' ' || {ntitle} AS sort,
                   {ntitle} AS nt,
                   count(*) OVER (PARTITION BY u.album_id) = 1 AS whole
            FROM units u
            JOIN albums al ON al.id = u.album_id
            JOIN artists ar ON ar.id = al.artist_id
        ), name_rg AS (
            -- A name with exactly one release group lends it to its albums without ids.
            SELECT name, min(rg::text) AS rg FROM named
            WHERE nt <> ''
            GROUP BY name HAVING count(DISTINCT rg) = 1
        ), keyed AS (
            SELECT n.*,
                   CASE WHEN n.rg IS NOT NULL THEN 'g:' || n.rg::text
                        WHEN n.rel IS NOT NULL THEN 'r:' || n.rel::text
                        WHEN nr.rg IS NOT NULL THEN 'g:' || nr.rg
                        ELSE 'n:' || n.name END AS key
            FROM named n
            LEFT JOIN name_rg nr ON nr.name = n.name
        ), groups AS (
            SELECT key, min(sort) AS sort FROM keyed
            WHERE key NOT LIKE 'n:%' OR nt <> ''
            GROUP BY key HAVING count(*) > 1
        ), paged AS (
            SELECT key, row_number() OVER (ORDER BY sort, key) AS g
            FROM groups ORDER BY sort, key OFFSET $1 LIMIT $2
        )
        SELECT (SELECT count(*) FROM groups),
               COALESCE((
                   SELECT jsonb_agg(jsonb_build_object(
                       'g', p.g, 'k', left(p.key, 1), 'album_id', k.album_id, 'title', k.title,
                       'artist', k.artist, 'year', k.year, 'folder', k.folder, 'whole', k.whole,
                       'track_ids', k.track_ids, 'codecs', k.codecs, 'bitrate', k.bitrate,
                       'duration_secs', k.duration_secs, 'plays', pl.n,
                       'added_ms', (extract(epoch FROM k.added) * 1000)::bigint)
                       ORDER BY p.g)
                   FROM paged p
                   JOIN keyed k ON k.key = p.key
                   CROSS JOIN LATERAL (
                       SELECT count(*) AS n FROM plays WHERE track_id = ANY (k.track_ids)) pl
               ), '[]'::jsonb)"
    );
    let (total, Json(members)): (i64, Json<Vec<AlbumCopy>>) = sqlx::query_as(&sql)
        .bind(offset)
        .bind(limit)
        .fetch_one(pool)
        .await?;
    Ok(Page {
        total,
        groups: grouped(members, |m| (m.g, m.k.as_str()), rank_albums),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: u128, codec: &str, bitrate: i32, plays: i64, added_ms: i64) -> TrackCopy {
        TrackCopy {
            g: 1,
            k: "n".into(),
            id: Uuid::from_u128(id),
            title: String::new(),
            artist: String::new(),
            album_id: Uuid::nil(),
            album_title: String::new(),
            path: String::new(),
            codec: codec.into(),
            bitrate: Some(bitrate),
            duration_secs: 0,
            plays,
            added_ms,
        }
    }

    fn order(mut v: Vec<TrackCopy>) -> Vec<u128> {
        rank_tracks(&mut v);
        v.iter().map(|t| t.id.as_u128()).collect()
    }

    #[test]
    fn songs_rank_lossless_then_bit_rate_then_plays_then_age() {
        assert_eq!(
            order(vec![
                track(1, "mp3", 320, 9, 0),
                track(2, "flac", 600, 0, 9)
            ]),
            [2, 1]
        );
        assert_eq!(
            order(vec![
                track(1, "flac", 900, 9, 0),
                track(2, "flac", 1411, 0, 9)
            ]),
            [2, 1]
        );
        assert_eq!(
            order(vec![
                track(1, "flac", 900, 0, 0),
                track(2, "flac", 900, 1, 9)
            ]),
            [2, 1]
        );
        assert_eq!(
            order(vec![
                track(1, "flac", 900, 0, 9),
                track(2, "flac", 900, 0, 1)
            ]),
            [2, 1]
        );
        assert_eq!(
            order(vec![
                track(2, "flac", 900, 0, 1),
                track(1, "flac", 900, 0, 1)
            ]),
            [1, 2]
        );
    }

    fn album(id: u128, songs: usize, codecs: &[&str], bitrate: i32) -> AlbumCopy {
        AlbumCopy {
            g: 1,
            k: "n".into(),
            album_id: Uuid::from_u128(id),
            title: String::new(),
            artist: String::new(),
            year: None,
            folder: String::new(),
            whole: true,
            track_ids: (0..songs)
                .map(|i| Uuid::from_u128(100 + i as u128))
                .collect(),
            codecs: codecs.iter().map(|c| c.to_string()).collect(),
            bitrate: Some(bitrate),
            duration_secs: 0,
            plays: 0,
            added_ms: 0,
        }
    }

    #[test]
    fn albums_rank_more_songs_first_and_lossless_only_when_every_song_is() {
        let mut v = vec![album(1, 9, &["flac"], 900), album(2, 10, &["mp3"], 320)];
        rank_albums(&mut v);
        assert_eq!(v[0].album_id.as_u128(), 2);
        let mut v = vec![
            album(1, 9, &["flac", "mp3"], 900),
            album(2, 9, &["flac"], 800),
        ];
        rank_albums(&mut v);
        assert_eq!(v[0].album_id.as_u128(), 2);
        assert!(!album(1, 1, &[], 0).lossless());
    }

    #[test]
    fn a_copy_of_part_of_an_album_is_named_by_its_first_song() {
        let mut a = album(1, 2, &["flac"], 900);
        assert_eq!(a.id(), Uuid::from_u128(1));
        a.whole = false;
        assert_eq!(a.id(), Uuid::from_u128(100));
    }

    #[test]
    fn rows_split_into_groups_in_order() {
        let mut a = track(1, "mp3", 1, 0, 0);
        let mut b = track(2, "flac", 1, 0, 0);
        let mut c = track(3, "flac", 1, 0, 0);
        (a.g, b.g, c.g) = (1, 1, 2);
        c.k = "m".into();
        let groups = grouped(vec![a, b, c], |m| (m.g, m.k.as_str()), rank_tracks);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].matched, "name");
        assert_eq!(groups[0].members[0].id.as_u128(), 2, "ranked");
        assert_eq!(groups[1].matched, "recording");
    }
}
