-- The artist genres the vibe map reads come before the rest of an artist's enrichment
-- (bio, images, similar artists, covers): a short genres pass asks MusicBrainz for them first.
-- genres_checked_at: when MusicBrainz last answered this artist's genres (or that it has
-- none); NULL while owed. genres_retry_at: the genres pass leaves the artist alone until then
-- (its claim, then the wait after a failed ask).
ALTER TABLE artists ADD COLUMN genres_checked_at timestamptz,
                    ADD COLUMN genres_retry_at timestamptz;

-- Artists whose enrichment already answered have had their genres asked.
UPDATE artists SET genres_checked_at = coalesce(last_enriched_at, now())
 WHERE enrichment_status IN ('completed', 'unresolvable');
