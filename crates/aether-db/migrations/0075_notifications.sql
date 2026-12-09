-- Notifications (M8, D-393; upstream `Notification`): alerts for one profile. A row with a
-- `group_key` is the profile's one alert for that cause: a new event replaces it, and it is
-- deleted once the cause is gone. `cleared` hides a row from the tray without deleting it.
CREATE TABLE notifications (
    id         uuid PRIMARY KEY,
    profile_id uuid NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    type       text NOT NULL,
    title      text NOT NULL,
    message    text,
    metadata   jsonb,
    read       boolean NOT NULL DEFAULT false,
    cleared    boolean NOT NULL DEFAULT false,
    group_key  text,
    created_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (profile_id, group_key)
);
CREATE INDEX notifications_tray_idx ON notifications (profile_id, cleared, created_at DESC);
CREATE INDEX notifications_group_idx ON notifications (group_key) WHERE group_key IS NOT NULL;

-- Soulseek downloads (D-393): one alert per profile and album for files that reached the library,
-- one for files that failed for good, each counting that album's files of the last day. Written
-- by the state change itself, so every path that finishes a download reports it.
CREATE FUNCTION slskd_download_notify() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE
    artist text := split_part(NEW.dest_rel, '/', 1);
    album  text := split_part(NEW.dest_rel, '/', 2);
    folder text := artist || '/' || album || '/';
    done   boolean := NEW.state = 'published';
    n      bigint;
BEGIN
    SELECT count(*) INTO n FROM slskd_downloads
     WHERE profile_id = NEW.profile_id AND state = NEW.state
       AND starts_with(dest_rel, folder) AND finished_at > now() - interval '1 day';
    INSERT INTO notifications (id, profile_id, type, title, message, metadata, group_key)
    VALUES (
        gen_random_uuid(), NEW.profile_id,
        CASE WHEN done THEN 'download_complete' ELSE 'download_failed' END,
        CASE WHEN done THEN 'Download Complete' ELSE 'Download Failed' END,
        CASE WHEN done
             THEN format('%s by %s: %s added to your library', album, artist,
                         CASE WHEN n = 1 THEN '1 file' ELSE n || ' files' END)
             ELSE format('%s by %s: %s could not be downloaded (%s)', album, artist,
                         CASE WHEN n = 1 THEN '1 file' ELSE n || ' files' END,
                         replace(COALESCE(NEW.failure_reason, 'failed'), '_', ' '))
        END,
        jsonb_build_object('artist', artist, 'album', album, 'files', n,
                           'reason', NEW.failure_reason, 'href', '/soulseek'),
        CASE WHEN done THEN 'slskd-done:' ELSE 'slskd-failed:' END || folder)
    ON CONFLICT (profile_id, group_key) DO UPDATE
       SET type = EXCLUDED.type, title = EXCLUDED.title, message = EXCLUDED.message,
           metadata = EXCLUDED.metadata, read = false, cleared = false, created_at = now();
    RETURN NEW;
END $$;

CREATE TRIGGER slskd_downloads_notify
    AFTER UPDATE OF state ON slskd_downloads
    FOR EACH ROW
    WHEN (NEW.state IS DISTINCT FROM OLD.state AND NEW.state IN ('published', 'failed')
          AND NEW.profile_id IS NOT NULL)
    EXECUTE FUNCTION slskd_download_notify();
