-- A starred song and a hearted song are one thing: the track is in the profile's favourites
-- playlist (D-400). Items remember when they were added, which Subsonic answers as `starred`.
ALTER TABLE playlist_items ADD COLUMN added_at timestamptz NOT NULL DEFAULT now();

-- Song stars made before this move into the favourites, oldest first, after what is there.
INSERT INTO playlists (id, profile_id, name, is_favorites)
SELECT gen_random_uuid(), s.profile_id, 'Favourites', true
  FROM (SELECT DISTINCT profile_id FROM stars WHERE track_id IS NOT NULL) s
ON CONFLICT (profile_id) WHERE is_favorites DO NOTHING;

INSERT INTO playlist_items (id, playlist_id, track_id, sort, added_at)
SELECT gen_random_uuid(), p.id, s.track_id,
       COALESCE((SELECT max(i.sort) FROM playlist_items i WHERE i.playlist_id = p.id), -1)
         + row_number() OVER (PARTITION BY p.id ORDER BY s.starred_at, s.id),
       s.starred_at
  FROM stars s
  JOIN playlists p ON p.profile_id = s.profile_id AND p.is_favorites
 WHERE s.track_id IS NOT NULL
   AND NOT EXISTS (SELECT 1 FROM playlist_items o WHERE o.playlist_id = p.id AND o.track_id = s.track_id);

DELETE FROM stars WHERE track_id IS NOT NULL;
