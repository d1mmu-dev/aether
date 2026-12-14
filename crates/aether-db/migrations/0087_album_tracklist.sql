-- An album's MusicBrainz tracklist (D-402): the album page shows the tracks the library lacks,
-- greyed. Filled by the tracklist pass, never on a page view.
CREATE TABLE album_tracklist (
    album_id       uuid NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    disc           integer NOT NULL,
    number         integer NOT NULL,
    title          text NOT NULL,
    length_secs    integer,
    recording_mbid uuid,
    PRIMARY KEY (album_id, disc, number)
);

-- tracklist_checked_at: when MusicBrainz last answered (asked again after 90 days);
-- tracklist_source: the album's own release (else release group) MBID that answer is for, NULL
-- when the release group came from the artist's discography (a changed MBID asks again and the
-- page shows nothing meanwhile); tracklist_retry_at: the pass leaves the album alone until then.
ALTER TABLE albums ADD COLUMN tracklist_checked_at timestamptz,
                   ADD COLUMN tracklist_source uuid,
                   ADD COLUMN tracklist_retry_at timestamptz;
