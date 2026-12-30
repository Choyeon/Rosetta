CREATE TABLE activities (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    author_id BIGINT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    content TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('say','article','update','notice','link')),
    is_published BOOLEAN NOT NULL,
    likes_count BIGINT NOT NULL DEFAULT 0 CHECK (likes_count >= 0),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX activities_timeline ON activities(is_published, created_at DESC, id DESC);
CREATE INDEX activities_author ON activities(author_id);

CREATE TABLE polls (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL CHECK (length(title) BETWEEN 1 AND 200),
    description TEXT CHECK (length(description) <= 500),
    post_id BIGINT REFERENCES posts(id) ON DELETE CASCADE,
    is_active BOOLEAN NOT NULL,
    allow_multiple BOOLEAN NOT NULL,
    show_results BOOLEAN NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX polls_latest ON polls(created_at DESC, id DESC);
CREATE INDEX polls_post ON polls(post_id, created_at DESC, id DESC);
CREATE TABLE poll_choices (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    poll_id BIGINT NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 200),
    position BIGINT NOT NULL CHECK (position BETWEEN 0 AND 19),
    UNIQUE(poll_id, position)
);

-- Each submission has a single ballot, even for a multiple-choice poll.
-- NULL user IDs allow anonymous ballots and preserve totals on account removal.
CREATE TABLE poll_ballots (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    poll_id BIGINT NOT NULL REFERENCES polls(id) ON DELETE CASCADE,
    user_id BIGINT REFERENCES users(id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX poll_once ON poll_ballots(poll_id, user_id);
CREATE INDEX ballots_user ON poll_ballots(user_id);
CREATE TABLE poll_votes (
    ballot_id BIGINT NOT NULL REFERENCES poll_ballots(id) ON DELETE CASCADE,
    choice_id BIGINT NOT NULL REFERENCES poll_choices(id) ON DELETE CASCADE,
    PRIMARY KEY(ballot_id, choice_id)
);
CREATE INDEX votes_choice ON poll_votes(choice_id);
UPDATE rosetta_rust_schema SET version = 36 WHERE id = 1;
