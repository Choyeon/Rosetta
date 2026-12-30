-- Counts start at upgrade. A restored post keeps its reads, a new occupant starts at zero.
ALTER TABLE posts ADD COLUMN views BIGINT NOT NULL DEFAULT 0 CHECK (views >= 0);
ALTER TABLE post_trash ADD COLUMN views BIGINT NOT NULL DEFAULT 0 CHECK (views >= 0);
UPDATE rosetta_rust_schema SET version = 14 WHERE id = 1;
