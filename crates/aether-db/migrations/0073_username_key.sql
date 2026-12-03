-- A username's fold key, computed in Rust (`aether_db::users::username_key`, M8, D-390): lower
-- case, compatibility-decomposed, combining marks dropped, so matching no longer depends on the
-- database's locale and look-alikes (`i̇vy`, `ivy`) cannot both exist. The server fills it for
-- older rows at start; a row it could not fill (its key is taken) is still found by name.
ALTER TABLE users ADD COLUMN username_key text;
CREATE UNIQUE INDEX users_username_key ON users (username_key);

-- The one account a typed name names: the account holding its key, unless an older account the
-- server could not give a key has exactly that name (case aside), which then wins.
CREATE FUNCTION user_named(typed text, typed_key text) RETURNS uuid
    LANGUAGE sql STABLE AS
$$ SELECT id FROM users
    WHERE username_key = typed_key OR (username_key IS NULL AND lower(username) = lower(typed))
    ORDER BY (username_key IS NULL AND lower(username) = lower(typed)) DESC, created_at, id
    LIMIT 1 $$;
