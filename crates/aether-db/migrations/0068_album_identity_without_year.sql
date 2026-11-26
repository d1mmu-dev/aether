-- Album identity is (album artist, title key); the year no longer splits an album (owner
-- decision 2026-11-26; upstream `Album @@unique([artistId, identityKey])`). Edition markers stay
-- in the title key, so "Record (Deluxe)" remains its own album; file tags are untouched.
--
-- Rows that only the year kept apart merge into one canonical row before the index changes.
-- Every reference to a merged row is moved, merged or archived explicitly (nothing relies on
-- ON DELETE CASCADE); a merged row and every reference row that cannot move are kept in
-- `album_merge_archive`.
--
-- Canonical row per (artist_id, title_key): the one with autotag history (identity_source
-- 'autotag' or any autotag run), then the oldest (created_at), then the smallest id. Autotag
-- runs restore `album_before` onto their own row on undo, so two rows with autotag history in
-- one group cannot merge: the migration then fails, changing nothing, and names the rows.

CREATE TABLE album_merge_archive (
    merged_album_id    uuid PRIMARY KEY,        -- the deleted row's id (no FK: it is gone)
    canonical_album_id uuid NOT NULL,           -- the row it merged into, when it merged
    merged_at          timestamptz NOT NULL DEFAULT now(),
    album              jsonb NOT NULL,          -- the merged row as it was (to_jsonb, no search)
    displaced          jsonb NOT NULL DEFAULT '{}'::jsonb  -- {table: [rows]} that did not move
);

DO $$
DECLARE
    bad text;
BEGIN
    SELECT string_agg(ids, '; ' ORDER BY ids) INTO bad FROM (
        SELECT string_agg(a.id::text, ', ' ORDER BY a.id) AS ids
        FROM albums a
        WHERE a.identity_source = 'autotag'
           OR EXISTS (SELECT 1 FROM autotag_runs r WHERE r.album_id = a.id)
        GROUP BY a.artist_id, a.title_key
        HAVING count(*) > 1) g;
    IF bad IS NOT NULL THEN
        RAISE EXCEPTION 'migration 0068: albums with the same artist and title that differ only by year cannot merge, because more than one of them has autotag history (an applied identity or apply/undo runs): %. Undo all but one autotag apply of each group (or delete its runs) with the previous version, then upgrade again.', bad;
    END IF;
END $$;

-- Every member of a duplicate group: rank 1 is the canonical row.
CREATE TEMP TABLE album_group ON COMMIT DROP AS
SELECT id AS album, first_value(id) OVER w AS canonical, row_number() OVER w AS rank
FROM (
    SELECT a.*, (a.identity_source = 'autotag'
                 OR EXISTS (SELECT 1 FROM autotag_runs r WHERE r.album_id = a.id)) AS tagged,
           count(*) OVER (PARTITION BY a.artist_id, a.title_key) AS members
    FROM albums a) a
WHERE members > 1
WINDOW w AS (PARTITION BY artist_id, title_key ORDER BY tagged DESC, created_at, id);
ALTER TABLE album_group ADD PRIMARY KEY (album);
-- Where a displaced row of the group is archived: its own album when that one merges, else
-- (a canonical row's own reference that lost) the group's first merged album.
ALTER TABLE album_group ADD COLUMN home uuid;
UPDATE album_group g SET home = CASE WHEN g.rank > 1 THEN g.album
    ELSE (SELECT h.album FROM album_group h WHERE h.canonical = g.canonical AND h.rank = 2) END;

CREATE TEMP TABLE displaced (home uuid NOT NULL, kind text NOT NULL, row jsonb NOT NULL)
    ON COMMIT DROP;

INSERT INTO album_merge_archive (merged_album_id, canonical_album_id, album)
SELECT g.album, g.canonical, to_jsonb(a) - 'search'
FROM album_group g JOIN albums a ON a.id = g.album
WHERE g.rank > 1;

-- Stars: one per profile; the canonical row's own, else the first merged one; the earliest time.
CREATE TEMP TABLE star_pick ON COMMIT DROP AS
SELECT s.id, g.canonical, g.home,
       row_number() OVER (PARTITION BY g.canonical, s.profile_id ORDER BY g.rank, s.id) AS rn,
       min(s.starred_at) OVER (PARTITION BY g.canonical, s.profile_id) AS first_at
FROM stars s JOIN album_group g ON g.album = s.album_id;
INSERT INTO displaced
SELECT p.home, 'stars', to_jsonb(s) FROM stars s JOIN star_pick p ON p.id = s.id WHERE p.rn > 1;
DELETE FROM stars s USING star_pick p WHERE p.id = s.id AND p.rn > 1;
UPDATE stars s SET album_id = p.canonical, starred_at = p.first_at
FROM star_pick p WHERE p.id = s.id AND p.rn = 1
  AND (s.album_id, s.starred_at) IS DISTINCT FROM (p.canonical, p.first_at);

-- Ratings: one per profile, the latest one given (then the canonical row's).
CREATE TEMP TABLE rating_pick ON COMMIT DROP AS
SELECT r.id, g.canonical, g.home,
       row_number() OVER (PARTITION BY g.canonical, r.profile_id
                          ORDER BY r.rated_at DESC, g.rank, r.id) AS rn
FROM ratings r JOIN album_group g ON g.album = r.album_id;
INSERT INTO displaced
SELECT p.home, 'ratings', to_jsonb(r) FROM ratings r JOIN rating_pick p ON p.id = r.id WHERE p.rn > 1;
DELETE FROM ratings r USING rating_pick p WHERE p.id = r.id AND p.rn > 1;
UPDATE ratings r SET album_id = p.canonical
FROM rating_pick p WHERE p.id = r.id AND p.rn = 1 AND r.album_id <> p.canonical;

-- MusicBrainz album genres: the canonical row's, else those of the first merged row that has
-- any. A merged row's file genres are derived; they are archived and recomputed below.
CREATE TEMP TABLE genre_source ON COMMIT DROP AS
SELECT DISTINCT ON (g.canonical) g.canonical, g.album
FROM album_genres ag JOIN album_group g ON g.album = ag.album_id
WHERE ag.source = 'musicbrainz'
ORDER BY g.canonical, g.rank;
INSERT INTO displaced
SELECT g.home, 'album_genres', to_jsonb(ag)
FROM album_genres ag JOIN album_group g ON g.album = ag.album_id
WHERE g.rank > 1
  AND NOT (ag.source = 'musicbrainz'
           AND EXISTS (SELECT 1 FROM genre_source s WHERE s.album = g.album));
DELETE FROM album_genres ag USING album_group g
WHERE g.album = ag.album_id AND g.rank > 1
  AND NOT (ag.source = 'musicbrainz'
           AND EXISTS (SELECT 1 FROM genre_source s WHERE s.album = g.album));
UPDATE album_genres ag SET album_id = s.canonical
FROM genre_source s WHERE s.album = ag.album_id AND s.album <> s.canonical;

-- Autotag state (album state row and its candidates): the canonical row's, else that of the
-- first merged row that has any; queued and running jobs of a merged row follow the album.
CREATE TEMP TABLE autotag_source ON COMMIT DROP AS
SELECT DISTINCT ON (g.canonical) g.canonical, g.album
FROM album_group g
WHERE EXISTS (SELECT 1 FROM autotag_albums x WHERE x.album_id = g.album)
   OR EXISTS (SELECT 1 FROM autotag_candidates c WHERE c.album_id = g.album)
ORDER BY g.canonical, g.rank;
INSERT INTO displaced
SELECT g.home, 'autotag_albums', to_jsonb(x)
FROM autotag_albums x JOIN album_group g ON g.album = x.album_id
WHERE g.rank > 1 AND NOT EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album);
INSERT INTO displaced
SELECT g.home, 'autotag_candidates', to_jsonb(c)
FROM autotag_candidates c JOIN album_group g ON g.album = c.album_id
WHERE g.rank > 1 AND NOT EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album);
DELETE FROM autotag_albums x USING album_group g
WHERE g.album = x.album_id AND g.rank > 1
  AND NOT EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album);
DELETE FROM autotag_candidates c USING album_group g
WHERE g.album = c.album_id AND g.rank > 1
  AND NOT EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album);
UPDATE autotag_candidates c SET album_id = s.canonical
FROM autotag_source s WHERE s.album = c.album_id AND s.album <> s.canonical;
UPDATE autotag_albums x SET album_id = s.canonical
FROM autotag_source s WHERE s.album = x.album_id AND s.album <> s.canonical;
-- Only an autotag job whose state moved may follow its album. Otherwise it could replace
-- a canonical album's skipped/chosen state. Preserve then cancel displaced jobs instead.
INSERT INTO displaced
SELECT g.home, 'jobs', to_jsonb(j)
FROM jobs j JOIN album_group g ON j.payload ->> 'albumId' = g.album::text
WHERE g.rank > 1 AND j.state IN ('queued', 'running')
  AND NOT (j.queue = 'autotag'
           AND EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album));
UPDATE jobs j SET state = 'failed', last_error = 'album merged by migration 0068',
                  finished_at = now(), locked_until = NULL
FROM album_group g
WHERE g.rank > 1 AND j.state IN ('queued', 'running') AND j.payload ->> 'albumId' = g.album::text
  AND NOT (j.queue = 'autotag'
           AND EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album));
UPDATE jobs j SET payload = jsonb_set(j.payload, '{albumId}', to_jsonb(g.canonical::text))
FROM album_group g
WHERE g.rank > 1 AND j.state IN ('queued', 'running') AND j.payload ->> 'albumId' = g.album::text
  AND j.queue = 'autotag'
  AND EXISTS (SELECT 1 FROM autotag_source s WHERE s.album = g.album);

-- Album-artist vote cache: the canonical row's, else the first merged row's.
CREATE TEMP TABLE vote_source ON COMMIT DROP AS
SELECT DISTINCT ON (g.canonical) g.canonical, g.album
FROM album_votes v JOIN album_group g ON g.album = v.album_id
ORDER BY g.canonical, g.rank;
INSERT INTO displaced
SELECT g.home, 'album_votes', to_jsonb(v)
FROM album_votes v JOIN album_group g ON g.album = v.album_id
WHERE g.rank > 1 AND NOT EXISTS (SELECT 1 FROM vote_source s WHERE s.album = g.album);
DELETE FROM album_votes v USING album_group g
WHERE g.album = v.album_id AND g.rank > 1
  AND NOT EXISTS (SELECT 1 FROM vote_source s WHERE s.album = g.album);
UPDATE album_votes v SET album_id = s.canonical
FROM vote_source s WHERE s.album = v.album_id AND s.album <> s.canonical;

-- Organizer run scopes name the canonical row instead, once, in first-seen order.
UPDATE organizer_runs o SET album_ids = (
    SELECT array_agg(id ORDER BY first)
    FROM (SELECT COALESCE(g.canonical, u.id) AS id, min(u.n) AS first
          FROM unnest(o.album_ids) WITH ORDINALITY AS u(id, n)
          LEFT JOIN album_group g ON g.album = u.id
          GROUP BY 1) x)
WHERE o.album_ids && ARRAY(SELECT album FROM album_group WHERE rank > 1);

-- Tracks: re-parented only; their file data, tags and ML state are untouched.
UPDATE tracks t SET album_id = g.canonical, updated_at = now()
FROM album_group g WHERE g.album = t.album_id AND g.rank > 1;

-- Archive the canonical row too: its derived cover, IDs and year may be replaced below.
INSERT INTO displaced
SELECT g.home, 'canonical_before', to_jsonb(a) - 'search'
FROM album_group g JOIN albums a ON a.id = g.album
WHERE g.rank = 1;

-- Empty fields of the canonical row take the first merged row's value; a person's choice
-- (source 'user') replaces a value the person did not choose. Value and source move together.
-- Every merged value stays in the archive.
UPDATE albums c SET
    release_mbid = m.release_mbid, release_mbid_source = m.release_mbid_source
FROM (SELECT DISTINCT ON (g.canonical) g.canonical, a.release_mbid, a.release_mbid_source
      FROM album_group g JOIN albums a ON a.id = g.album
      WHERE g.rank > 1 AND a.release_mbid IS NOT NULL
      ORDER BY g.canonical, a.release_mbid_source = 'user' DESC, g.rank) m
WHERE c.id = m.canonical
  AND (c.release_mbid IS NULL
       OR (m.release_mbid_source = 'user' AND c.release_mbid_source IS DISTINCT FROM 'user'));
UPDATE albums c SET
    release_group_mbid = m.release_group_mbid, release_group_mbid_source = m.release_group_mbid_source
FROM (SELECT DISTINCT ON (g.canonical) g.canonical, a.release_group_mbid, a.release_group_mbid_source
      FROM album_group g JOIN albums a ON a.id = g.album
      WHERE g.rank > 1 AND a.release_group_mbid IS NOT NULL
      ORDER BY g.canonical, a.release_group_mbid_source = 'user' DESC, g.rank) m
WHERE c.id = m.canonical
  AND (c.release_group_mbid IS NULL
       OR (m.release_group_mbid_source = 'user'
           AND c.release_group_mbid_source IS DISTINCT FROM 'user'));
UPDATE albums c SET image_path = m.image_path, image_source = m.image_source
FROM (SELECT DISTINCT ON (g.canonical) g.canonical, a.image_path, a.image_source
      FROM album_group g JOIN albums a ON a.id = g.album
      WHERE g.rank > 1 AND a.image_path IS NOT NULL
      ORDER BY g.canonical, a.image_source = 'user' DESC, g.rank) m
WHERE c.id = m.canonical
  AND (c.image_path IS NULL
       OR (m.image_source = 'user' AND c.image_source IS DISTINCT FROM 'user'));
UPDATE albums c SET
    label = COALESCE(c.label, m.label),
    display_title = COALESCE(c.display_title, m.display_title),
    display_year = COALESCE(c.display_year, m.display_year),
    user_genres = COALESCE(c.user_genres, m.user_genres),
    is_compilation = c.is_compilation OR m.is_compilation
FROM (SELECT g.canonical,
             (array_agg(a.label ORDER BY g.rank) FILTER (WHERE a.label IS NOT NULL))[1] AS label,
             (array_agg(a.display_title ORDER BY g.rank)
                  FILTER (WHERE a.display_title IS NOT NULL))[1] AS display_title,
             (array_agg(a.display_year ORDER BY g.rank)
                  FILTER (WHERE a.display_year IS NOT NULL))[1] AS display_year,
             (SELECT a2.user_genres FROM album_group g2 JOIN albums a2 ON a2.id = g2.album
              WHERE g2.canonical = g.canonical AND g2.rank > 1 AND a2.user_genres IS NOT NULL
              ORDER BY g2.rank LIMIT 1) AS user_genres,
             bool_or(a.is_compilation) AS is_compilation
      FROM album_group g JOIN albums a ON a.id = g.album
      WHERE g.rank > 1
      GROUP BY g.canonical) m
WHERE c.id = m.canonical;

UPDATE album_merge_archive x SET displaced = COALESCE((
    SELECT jsonb_object_agg(kind, rows)
    FROM (SELECT kind, jsonb_agg(row ORDER BY row::text) AS rows
          FROM displaced d WHERE d.home = x.merged_album_id GROUP BY kind) k), '{}'::jsonb);

-- Nothing may still point at a merged row: fail rather than let a cascade drop it.
DO $$
DECLARE
    left_over text;
BEGIN
    SELECT string_agg(t, ', ') INTO left_over FROM (
        SELECT 'tracks' AS t FROM tracks WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'stars' FROM stars WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'ratings' FROM ratings WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'album_genres' FROM album_genres WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'autotag_albums' FROM autotag_albums WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'autotag_candidates' FROM autotag_candidates WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'autotag_runs' FROM autotag_runs WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)
        UNION SELECT 'album_votes' FROM album_votes WHERE album_id IN (SELECT album FROM album_group WHERE rank > 1)) r;
    IF left_over IS NOT NULL THEN
        RAISE EXCEPTION 'migration 0068: references to merged albums remain in %', left_over;
    END IF;
END $$;
DELETE FROM albums a USING album_group g WHERE g.album = a.id AND g.rank > 1;

-- What a canonical row derives from its tracks, as the scanner does: the year (the most
-- common one among present tracks, the earliest on a tie; an autotagged row keeps its
-- applied year; no present year keeps the row's), the tracks' year-conflict flags, the tag
-- MBIDs (`library::refresh_album_mbids`) and the file genres (`genres::recompute_file_genres`).
UPDATE albums c SET year = y.year
FROM (SELECT DISTINCT ON (t.album_id) t.album_id, t.year
      FROM tracks t
      WHERE t.album_id IN (SELECT canonical FROM album_group) AND t.missing_since IS NULL
        AND t.year IS NOT NULL
      GROUP BY t.album_id, t.year
      ORDER BY t.album_id, count(*) DESC, t.year) y
WHERE c.id = y.album_id AND c.identity_source <> 'autotag' AND c.year IS DISTINCT FROM y.year;

UPDATE tracks t SET guessed = jsonb_set(t.guessed, '{yearConflict}',
                                        to_jsonb(t.year IS NOT NULL AND t.year IS DISTINCT FROM b.year)),
                    updated_at = now()
FROM albums b
WHERE b.id = t.album_id AND b.id IN (SELECT canonical FROM album_group)
  AND (t.guessed -> 'yearConflict')
      IS DISTINCT FROM to_jsonb(t.year IS NOT NULL AND t.year IS DISTINCT FROM b.year);

UPDATE albums a SET
    release_mbid = CASE WHEN a.release_mbid_source IS NULL OR a.release_mbid_source = 'tag'
                        THEN d.rel ELSE a.release_mbid END,
    release_mbid_source = CASE WHEN a.release_mbid_source IS NULL OR a.release_mbid_source = 'tag'
                               THEN CASE WHEN d.rel IS NOT NULL THEN 'tag' END
                               ELSE a.release_mbid_source END,
    release_group_mbid = CASE
        WHEN a.release_group_mbid_source IS NULL OR a.release_group_mbid_source = 'tag' THEN d.rg
        WHEN a.release_group_mbid_source = 'acoustid' THEN COALESCE(d.rg, a.release_group_mbid)
        ELSE a.release_group_mbid END,
    release_group_mbid_source = CASE
        WHEN a.release_group_mbid_source IS NULL OR a.release_group_mbid_source = 'tag'
            THEN CASE WHEN d.rg IS NOT NULL THEN 'tag' END
        WHEN a.release_group_mbid_source = 'acoustid'
            THEN CASE WHEN d.rg IS NOT NULL THEN 'tag' ELSE 'acoustid' END
        ELSE a.release_group_mbid_source END
FROM (SELECT c.id,
             (SELECT tag_release_mbid FROM tracks
              WHERE album_id = c.id AND missing_since IS NULL AND tag_release_mbid IS NOT NULL
              GROUP BY tag_release_mbid ORDER BY count(*) DESC, tag_release_mbid LIMIT 1) AS rel,
             (SELECT tag_release_group_mbid FROM tracks
              WHERE album_id = c.id AND missing_since IS NULL AND tag_release_group_mbid IS NOT NULL
              GROUP BY tag_release_group_mbid ORDER BY count(*) DESC, tag_release_group_mbid
              LIMIT 1) AS rg
      FROM albums c WHERE c.id IN (SELECT canonical FROM album_group)) d
WHERE a.id = d.id;

DELETE FROM album_genres WHERE source = 'file' AND album_id IN (SELECT canonical FROM album_group);
INSERT INTO album_genres (album_id, genre_id, source, rank)
SELECT album_id, genre_id, 'file', (rn - 1)::int2 FROM (
    SELECT t.album_id, tg.genre_id,
           row_number() OVER (PARTITION BY t.album_id
                              ORDER BY count(DISTINCT t.id) DESC, g.name, g.id) AS rn
    FROM tracks t
    JOIN track_genres tg ON tg.track_id = t.id AND tg.source = 'file'
    JOIN genres g ON g.id = tg.genre_id
    WHERE t.album_id IN (SELECT canonical FROM album_group) AND t.missing_since IS NULL
    GROUP BY t.album_id, tg.genre_id, g.name, g.id
) ranked
WHERE rn <= 5;

DROP INDEX albums_identity_key;
-- Identity is (artist, title key); the year is the album's attribute, not its identity.
CREATE UNIQUE INDEX albums_identity_key ON albums (artist_id, title_key);
