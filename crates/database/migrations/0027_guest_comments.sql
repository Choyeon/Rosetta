-- A guest must remain distinguishable from a deleted account.
ALTER TABLE posts ADD COLUMN allow_comments BOOLEAN NOT NULL DEFAULT TRUE CHECK (allow_comments IN (TRUE,FALSE));
ALTER TABLE post_trash ADD COLUMN allow_comments BOOLEAN NOT NULL DEFAULT TRUE CHECK (allow_comments IN (TRUE,FALSE));
ALTER TABLE comments ADD COLUMN guest_network TEXT CHECK (length(guest_network) BETWEEN 1 AND 48);
ALTER TABLE comments ADD COLUMN author_website TEXT CHECK (length(author_website) BETWEEN 1 AND 200);
ALTER TABLE comments ADD COLUMN author_email TEXT CHECK (length(author_email) BETWEEN 1 AND 254);
ALTER TABLE comments ADD COLUMN qq TEXT CHECK (length(qq) BETWEEN 1 AND 11);
ALTER TABLE comments ADD COLUMN github TEXT CHECK (length(github) BETWEEN 1 AND 39);
ALTER TABLE comments ADD COLUMN avatar_source TEXT CHECK (length(avatar_source) BETWEEN 1 AND 8);
CREATE INDEX comments_guest ON comments(post_id,guest_network,created_at DESC);
ALTER TABLE comment_trash ADD COLUMN guest_network TEXT CHECK (length(guest_network) BETWEEN 1 AND 48);
ALTER TABLE comment_trash ADD COLUMN author_website TEXT CHECK (length(author_website) BETWEEN 1 AND 200);
ALTER TABLE comment_trash ADD COLUMN author_email TEXT CHECK (length(author_email) BETWEEN 1 AND 254);
ALTER TABLE comment_trash ADD COLUMN qq TEXT CHECK (length(qq) BETWEEN 1 AND 11);
ALTER TABLE comment_trash ADD COLUMN github TEXT CHECK (length(github) BETWEEN 1 AND 39);
ALTER TABLE comment_trash ADD COLUMN avatar_source TEXT CHECK (length(avatar_source) BETWEEN 1 AND 8);
CREATE INDEX comment_trash_guest ON comment_trash(post_id,guest_network,created_at DESC);
UPDATE rosetta_rust_schema SET version=27 WHERE id=1;
