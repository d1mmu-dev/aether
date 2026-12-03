-- Each profile's own Apple podcast chart country (D-319). NULL means "not chosen": the profile then
-- follows the server-wide `settings_kv.podcastChartCountry`, else `us`. Only lowercase ISO 3166
-- alpha-2 shaped codes are stored.
ALTER TABLE user_settings
    ADD COLUMN podcast_chart_country text CHECK (podcast_chart_country ~ '^[a-z]{2}$');
