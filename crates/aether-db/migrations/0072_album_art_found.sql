-- Whether an album has a picture of its own, embedded in a file or next to the files (D-385).
-- NULL: not looked at yet. Lists send no cover address for an album with `false` and no stored
-- image, so the browser does not ask the cover route for a picture it would answer 404 for.
ALTER TABLE albums ADD COLUMN art_found boolean;
