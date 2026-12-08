-- Audit D-5: prune finished jobs without a sequential scan of the live queue.
CREATE INDEX jobs_finished ON jobs (finished_at)
    WHERE state IN ('done', 'failed') AND finished_at IS NOT NULL;
