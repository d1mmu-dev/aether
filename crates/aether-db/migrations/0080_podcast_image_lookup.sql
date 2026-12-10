-- The external-cover proxy serves only images the server itself knows (security review C-N1):
-- one equality lookup per cover miss.
CREATE INDEX podcasts_image_url ON podcasts USING hash (image_url);
CREATE INDEX podcast_episodes_image_url ON podcast_episodes USING hash (image_url);
