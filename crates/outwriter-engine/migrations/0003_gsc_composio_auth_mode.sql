CREATE TABLE gsc_connections_new (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    property_url TEXT NOT NULL,
    auth_mode TEXT NOT NULL CHECK (auth_mode IN ('oauth', 'service_account', 'composio')),
    account_email TEXT,
    secret_ref TEXT NOT NULL,
    last_synced_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO gsc_connections_new (
    id, product_id, property_url, auth_mode, account_email,
    secret_ref, last_synced_at, last_error, created_at, updated_at
)
SELECT
    id, product_id, property_url, auth_mode, account_email,
    secret_ref, last_synced_at, last_error, created_at, updated_at
FROM gsc_connections;

DROP TABLE gsc_connections;

ALTER TABLE gsc_connections_new RENAME TO gsc_connections;

CREATE INDEX IF NOT EXISTS idx_gsc_connections_product_id ON gsc_connections(product_id);
