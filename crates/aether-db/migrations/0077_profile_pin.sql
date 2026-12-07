-- The optional profile PIN (audit A-1, D-249): an argon2 hash. A switch into the main profile,
-- or out of a Kids profile, asks for it; without one it asks for the account password.
ALTER TABLE users ADD COLUMN profile_pin_hash text;
