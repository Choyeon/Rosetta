-- Existing installations have no email addresses. NULL is not a shared placeholder.
ALTER TABLE users ADD COLUMN session_version BIGINT NOT NULL DEFAULT 1 CHECK (session_version > 0);
UPDATE users SET session_version = version;
ALTER TABLE users ADD COLUMN nickname TEXT CHECK (length(nickname) <= 50);
ALTER TABLE users ADD COLUMN email TEXT CHECK (length(email) BETWEEN 1 AND 254);
ALTER TABLE users ADD COLUMN bio TEXT CHECK (length(bio) <= 500);
ALTER TABLE users ADD COLUMN website TEXT CHECK (length(website) <= 200);
ALTER TABLE users ADD COLUMN github TEXT CHECK (length(github) <= 200);
ALTER TABLE users ADD COLUMN qq TEXT CHECK (length(qq) <= 20);
ALTER TABLE users ADD COLUMN avatar TEXT CHECK (length(avatar) <= 500);
ALTER TABLE users ADD COLUMN cover_image TEXT CHECK (length(cover_image) <= 500);
ALTER TABLE users ADD COLUMN avatar_source TEXT NOT NULL DEFAULT 'auto'
    CHECK (avatar_source IN ('auto','custom','github','qq','gravatar'));
CREATE UNIQUE INDEX users_email_unique ON users(email);
UPDATE rosetta_rust_schema SET version = 9 WHERE id = 1;
