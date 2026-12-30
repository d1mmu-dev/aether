-- An artist's MusicBrainz albums and EPs (D-399): the artist page lists the ones the library
-- does not hold. Filled by the discography pass, never on a page view.
CREATE TABLE artist_discography (
    artist_id          uuid NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    release_group_mbid uuid NOT NULL,
    title              text NOT NULL,
    primary_type       text NOT NULL,
    first_release_date text,
    PRIMARY KEY (artist_id, release_group_mbid)
);

-- discography_checked_at: when MusicBrainz last answered (asked again after 30 days);
-- discography_mbid: the artist MBID that answer is for (a changed MBID asks again, and the
-- page shows nothing meanwhile); discography_retry_at: the pass leaves the artist alone until
-- then (claim, failed ask).
ALTER TABLE artists ADD COLUMN discography_checked_at timestamptz,
                    ADD COLUMN discography_mbid uuid,
                    ADD COLUMN discography_retry_at timestamptz;
