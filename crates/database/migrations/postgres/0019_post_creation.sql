-- The article key survives edits and first publication. Older releases only
-- retained publication time or, for an unpublished draft, its last save.
ALTER TABLE post_keys ADD COLUMN created_at TEXT NOT NULL DEFAULT '';
ALTER TABLE post_trash ADD COLUMN created_at TEXT NOT NULL DEFAULT '';

WITH original AS (
    SELECT k.slug, COALESCE(to_char(p.published_at AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS.US'), d.saved_at) AS stamp
    FROM post_keys k
    LEFT JOIN posts p ON p.slug=k.slug
    LEFT JOIN post_drafts d ON d.slug=k.slug
)
UPDATE post_keys SET created_at=replace(substr(stamp,1,19),' ','T')
    || '.' || substr(substr(stamp,21) || '000000000',1,9) || 'Z'
FROM original WHERE original.slug=post_keys.slug;

UPDATE post_trash SET created_at=replace(substr(COALESCE(published_at,draft_saved_at),1,19),' ','T')
    || '.' || substr(substr(COALESCE(published_at,draft_saved_at),21) || '000000000',1,9) || 'Z';

CREATE INDEX posts_owner ON posts(author_id,slug);
CREATE INDEX drafts_owner ON post_drafts(author_id,post_slug,slug);
UPDATE rosetta_rust_schema SET version=19 WHERE id=1;
