-- Deleting from the library on purpose (M10 S16, D-382). A song, album or artist deleted from the
-- app is logged like a retired one, with its own reason; one deleted while its file stays on disk is
-- also excluded, so the next scan or file event does not bring it back (until it is brought back).
ALTER TABLE removal_log DROP CONSTRAINT removal_log_reason_check;
ALTER TABLE removal_log ADD CONSTRAINT removal_log_reason_check
    CHECK (reason IN ('file-missing-grace', 'replaced-by-another-file', 'deleted', 'deleted-kept-on-disk'));

CREATE TABLE library_exclusions (
    path        text PRIMARY KEY,
    title       text        NOT NULL,
    artist_name text        NOT NULL,
    album_title text        NOT NULL,
    excluded_at timestamptz NOT NULL DEFAULT now()
);
