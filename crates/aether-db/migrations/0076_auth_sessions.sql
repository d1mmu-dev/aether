-- Server-side sign-in sessions (audit A-2, owner decision 2026-12-04): each sign-in holds one
-- opaque refresh token, stored as its SHA-256 only. A refresh rotates it; the previous hash stays
-- recognisable so a reused (stolen) token ends the session. Sign-out deletes the row.
CREATE TABLE auth_sessions (
    id            uuid PRIMARY KEY,
    account_id    uuid NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    -- The profile a refresh issues tokens for; a profile switch moves it.
    profile_id    uuid NOT NULL REFERENCES profiles (id) ON DELETE CASCADE,
    -- The account's token_version at sign-in: a later bump (password, 2FA, admin reset) ends the
    -- session unless the change carries it over (the session that made it).
    token_version integer NOT NULL,
    refresh_hash  bytea NOT NULL UNIQUE CHECK (length(refresh_hash) = 32),
    previous_hash bytea CHECK (length(previous_hash) = 32),
    rotated_at    timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now(),
    last_used_at  timestamptz NOT NULL DEFAULT now(),
    expires_at    timestamptz NOT NULL,
    -- Shown in a future session list; trimmed by the server.
    user_agent    text CHECK (length(user_agent) <= 200)
);
CREATE INDEX auth_sessions_account ON auth_sessions (account_id);
CREATE INDEX auth_sessions_profile ON auth_sessions (profile_id);
CREATE INDEX auth_sessions_previous ON auth_sessions (previous_hash) WHERE previous_hash IS NOT NULL;
CREATE INDEX auth_sessions_expires ON auth_sessions (expires_at);
