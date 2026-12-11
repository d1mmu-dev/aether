-- Where each CLAP vector was computed: true = a remote ML server, false = this hub.
-- NULL for vectors stored before this column (not known).
ALTER TABLE track_embeddings ADD COLUMN computed_remotely boolean;
