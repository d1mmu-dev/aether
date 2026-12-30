-- Each profile's graphic equalizer (D-418): ten band gains in dB at fixed frequencies (31 Hz to
-- 16 kHz, `aether_api_types::equalizer::FREQUENCIES`) and a pre-amplifier. No row means off and flat.
CREATE TABLE profile_equalizer (
    profile_id uuid PRIMARY KEY REFERENCES profiles (id) ON DELETE CASCADE,
    enabled boolean NOT NULL,
    preset text NOT NULL CHECK (preset ~ '^[a-z]{1,16}$'),
    preamp_db real NOT NULL CHECK (preamp_db BETWEEN -12 AND 12),
    gains_db real[] NOT NULL CHECK (
        cardinality(gains_db) = 10 AND -12 <= ALL (gains_db) AND 12 >= ALL (gains_db)
    ),
    updated_at timestamptz NOT NULL DEFAULT now()
);
