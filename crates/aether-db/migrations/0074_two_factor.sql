-- Two-factor sign-in (M8, D-391; upstream `User.twoFactor*`). 2FA is on exactly when `two_factor_secret`
-- is set. Secrets and the recovery list are sealed with the settings cipher; the list holds only
-- SHA-256 hashes. A setup waits in `two_factor_pending` for ten minutes until a code proves it.
-- `two_factor_last_step` is the newest authenticator step used, so a code cannot be used twice.
ALTER TABLE users
    ADD COLUMN two_factor_secret     bytea,
    ADD COLUMN two_factor_recovery   bytea,
    ADD COLUMN two_factor_pending    bytea,
    ADD COLUMN two_factor_pending_at timestamptz,
    ADD COLUMN two_factor_last_step  bigint NOT NULL DEFAULT 0;
