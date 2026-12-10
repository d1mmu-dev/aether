-- Kids profiles (D-246 follow-up, owner decision 2026-12-10): explicit music is hidden, and a
-- parent may limit a kids profile to approved artists, albums and playlists.

-- The file's advisory tag (ITUNESADVISORY / MP4 `rtng`): true explicit, false read and not
-- explicit, NULL not read yet (rows from before this column; a background pass fills them).
ALTER TABLE tracks ADD COLUMN explicit boolean;
CREATE INDEX tracks_explicit ON tracks (id) WHERE explicit;
CREATE INDEX tracks_explicit_unread ON tracks (id) WHERE explicit IS NULL;

-- What a kids profile may play. Empty: the whole library except explicit music.
CREATE TABLE kids_allowed (
    profile_id uuid NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    kind       text NOT NULL CHECK (kind IN ('artist', 'album', 'playlist')),
    item_id    uuid NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (profile_id, kind, item_id)
);
