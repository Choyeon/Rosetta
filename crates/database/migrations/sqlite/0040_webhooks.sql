CREATE TABLE webhook_endpoints (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL CHECK (length(name) BETWEEN 1 AND 100),
    url TEXT NOT NULL CHECK (length(url) BETWEEN 8 AND 500),
    provider TEXT NOT NULL CHECK (provider IN ('generic','github','feishu','email')),
    events TEXT NOT NULL,
    active BOOLEAN NOT NULL,
    secret_digest TEXT CHECK (secret_digest IS NULL OR length(secret_digest) = 64),
    created_by_id BIGINT REFERENCES users(id) ON DELETE SET NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX webhooks_latest ON webhook_endpoints(created_at DESC, id DESC);

CREATE TABLE webhook_deliveries (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    endpoint_id BIGINT NOT NULL REFERENCES webhook_endpoints(id) ON DELETE CASCADE,
    event_type TEXT NOT NULL,
    payload TEXT NOT NULL,
    status_code BIGINT,
    error TEXT,
    response_body TEXT,
    delivered_at TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX webhook_history ON webhook_deliveries(endpoint_id, created_at DESC, id DESC);
CREATE INDEX webhook_last_attempt ON webhook_deliveries(endpoint_id, delivered_at);

UPDATE rosetta_rust_schema SET version = 40 WHERE id = 1;
