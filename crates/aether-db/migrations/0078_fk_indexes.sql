-- Audit 1.0 D-6: an index on each foreign key whose parent rows are deleted in bulk (retired
-- tracks, removed albums/artists/episodes, pruned jobs). Without one, every deleted parent row
-- scans the whole child table in its referential-integrity trigger.
CREATE INDEX IF NOT EXISTS hidden_playlists_playlist_id_fk ON hidden_playlists (playlist_id);
CREATE INDEX IF NOT EXISTS organizer_journal_track_id_fk ON organizer_journal (track_id);
CREATE INDEX IF NOT EXISTS subsonic_bookmarks_track_id_fk ON subsonic_bookmarks (track_id);
CREATE INDEX IF NOT EXISTS stars_album_id_fk ON stars (album_id);
CREATE INDEX IF NOT EXISTS stars_artist_id_fk ON stars (artist_id);
CREATE INDEX IF NOT EXISTS stars_track_id_fk ON stars (track_id);
CREATE INDEX IF NOT EXISTS ratings_album_id_fk ON ratings (album_id);
CREATE INDEX IF NOT EXISTS ratings_artist_id_fk ON ratings (artist_id);
CREATE INDEX IF NOT EXISTS ratings_track_id_fk ON ratings (track_id);
CREATE INDEX IF NOT EXISTS autotag_runs_album_id_fk ON autotag_runs (album_id);
CREATE INDEX IF NOT EXISTS autotag_journal_track_id_fk ON autotag_journal (track_id);
CREATE INDEX IF NOT EXISTS track_tag_overrides_run_id_fk ON track_tag_overrides (run_id);
CREATE INDEX IF NOT EXISTS play_audit_ignore_track_id_fk ON play_audit_ignore (track_id);
CREATE INDEX IF NOT EXISTS podcast_progress_episode_id_fk ON podcast_progress (episode_id);
CREATE INDEX IF NOT EXISTS podcast_downloads_episode_id_fk ON podcast_downloads (episode_id);
CREATE INDEX IF NOT EXISTS slskd_downloads_job_id_fk ON slskd_downloads (job_id);
