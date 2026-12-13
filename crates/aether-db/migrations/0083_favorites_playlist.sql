-- Each profile's favourites: an ordinary playlist the heart button fills, listed first and
-- never deleted. At most one per profile.
ALTER TABLE playlists ADD COLUMN is_favorites boolean NOT NULL DEFAULT false;
CREATE UNIQUE INDEX playlists_favorites_idx ON playlists (profile_id) WHERE is_favorites;
