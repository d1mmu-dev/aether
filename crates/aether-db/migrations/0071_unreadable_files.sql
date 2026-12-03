-- Library files the scanner could not read (M10 S16, D-383; upstream's `Track.corrupt` list). A full
-- scan replaces the list; a single file event adds or drops its own path.
CREATE TABLE unreadable_files (
    path    text PRIMARY KEY,
    reason  text        NOT NULL,
    seen_at timestamptz NOT NULL DEFAULT now()
);
