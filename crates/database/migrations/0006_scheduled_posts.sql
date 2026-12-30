-- Scheduling authorizes exactly one saved draft. Discard, publish and trash
-- already delete that row. Restored drafts start without a schedule.
ALTER TABLE post_drafts ADD COLUMN scheduled_at TEXT
    CHECK (scheduled_at IS NULL OR (length(scheduled_at) = 30 AND substr(scheduled_at, 30, 1) = 'Z'));
CREATE INDEX post_drafts_due ON post_drafts(scheduled_at, slug)
    WHERE scheduled_at IS NOT NULL;
UPDATE rosetta_rust_schema SET version = 6 WHERE id = 1;
