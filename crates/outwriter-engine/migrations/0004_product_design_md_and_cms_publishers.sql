-- Add per-product DESIGN.md brand specification & extracted design tokens,
-- and expand integrations.kind CHECK constraint to support native Sanity CMS and Payload CMS publishers.

ALTER TABLE products ADD COLUMN design_md TEXT NOT NULL DEFAULT '';
ALTER TABLE products ADD COLUMN design_tokens_json TEXT NOT NULL DEFAULT '{}';

CREATE TABLE integrations_new (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('outrank_webhook', 'local_markdown', 'wordpress', 'sanity', 'payload')),
    config_json TEXT NOT NULL DEFAULT '{}',
    secret_ref TEXT,
    handles_updates INTEGER NOT NULL DEFAULT 1,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO integrations_new (
    id, product_id, name, kind, config_json, secret_ref,
    handles_updates, is_default, created_at, updated_at
)
SELECT
    id, product_id, name, kind, config_json, secret_ref,
    handles_updates, is_default, created_at, updated_at
FROM integrations;

DROP TABLE integrations;

ALTER TABLE integrations_new RENAME TO integrations;

CREATE INDEX IF NOT EXISTS idx_integrations_product_id ON integrations(product_id);
