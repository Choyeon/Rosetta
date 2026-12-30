-- Earlier previews did not record a join date. Leave it unknown for existing users.
ALTER TABLE users ADD COLUMN created_at TEXT;
CREATE TABLE user_preferences (
    user_id BIGINT NOT NULL PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    version BIGINT NOT NULL CHECK (version > 0),
    public_profile BOOLEAN NOT NULL DEFAULT TRUE,
    show_email BOOLEAN NOT NULL DEFAULT FALSE,
    show_posts BOOLEAN NOT NULL DEFAULT TRUE,
    show_comments BOOLEAN NOT NULL DEFAULT TRUE,
    show_stats BOOLEAN NOT NULL DEFAULT TRUE,
    show_social_links BOOLEAN NOT NULL DEFAULT TRUE,
    theme TEXT NOT NULL DEFAULT 'light' CHECK (theme IN ('light','dark','system')),
    notify_by_email BOOLEAN NOT NULL DEFAULT TRUE
);
-- v10 explicitly told account holders their profile was private.
INSERT INTO user_preferences(user_id,version,public_profile) SELECT id,1,FALSE FROM users;
UPDATE rosetta_rust_schema SET version = 10 WHERE id = 1;
