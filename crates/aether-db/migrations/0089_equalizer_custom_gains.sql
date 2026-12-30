-- The last hand-set equalizer gains (D-418), kept while a built-in preset plays so that "custom" can be
-- chosen again. NULL: none set yet.
ALTER TABLE profile_equalizer ADD COLUMN custom_gains_db real[] CHECK (
    cardinality(custom_gains_db) = 10
    AND -12 <= ALL (custom_gains_db) AND 12 >= ALL (custom_gains_db)
);
UPDATE profile_equalizer SET custom_gains_db = gains_db WHERE preset = 'custom';
