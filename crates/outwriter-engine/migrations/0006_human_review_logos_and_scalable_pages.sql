ALTER TABLE products ADD COLUMN logo_light_path TEXT;
ALTER TABLE products ADD COLUMN logo_dark_path TEXT;
ALTER TABLE products ADD COLUMN logo_has_wordmark INTEGER NOT NULL DEFAULT 0;
ALTER TABLE products ADD COLUMN scalable_hubs_config_json TEXT NOT NULL DEFAULT '{}';

ALTER TABLE keywords_storage ADD COLUMN content_collection TEXT NOT NULL DEFAULT 'blog';
ALTER TABLE keywords_storage ADD COLUMN target_path_prefix TEXT;

ALTER TABLE scheduled_keywords ADD COLUMN hold_for_human_review INTEGER NOT NULL DEFAULT 0;
ALTER TABLE scheduled_keywords ADD COLUMN content_collection TEXT NOT NULL DEFAULT 'blog';
ALTER TABLE scheduled_keywords ADD COLUMN target_path_prefix TEXT;

ALTER TABLE improvement_tasks ADD COLUMN is_manual INTEGER NOT NULL DEFAULT 0;

CREATE TEMP TABLE _tmp_article_revisions_0006 AS SELECT * FROM article_revisions;
CREATE TEMP TABLE _tmp_improvement_tasks_0006 AS SELECT id, article_id FROM improvement_tasks WHERE article_id IS NOT NULL;

CREATE TABLE articles_new (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    scheduled_keyword_id TEXT REFERENCES scheduled_keywords(id) ON DELETE SET NULL,
    keyword TEXT NOT NULL,
    title TEXT NOT NULL,
    slug TEXT NOT NULL,
    meta_description TEXT NOT NULL DEFAULT '',
    content_markdown TEXT NOT NULL DEFAULT '',
    content_html TEXT NOT NULL DEFAULT '',
    image_url TEXT,
    image_local_path TEXT,
    image_alt TEXT NOT NULL DEFAULT '',
    tags_json TEXT NOT NULL DEFAULT '[]',
    seo_score INTEGER NOT NULL DEFAULT 0,
    seo_breakdown_json TEXT NOT NULL DEFAULT '{}',
    fact_audit_json TEXT NOT NULL DEFAULT '{}',
    slop_lint_json TEXT NOT NULL DEFAULT '{}',
    word_count INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'human_review', 'ready', 'published', 'publish_failed')),
    published_at TEXT,
    publish_error TEXT,
    force_published INTEGER NOT NULL DEFAULT 0,
    force_published_at TEXT,
    content_collection TEXT NOT NULL DEFAULT 'blog',
    target_path_prefix TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

INSERT INTO articles_new (
    id, product_id, scheduled_keyword_id, keyword, title, slug,
    meta_description, content_markdown, content_html, image_url,
    image_local_path, image_alt, tags_json, seo_score, seo_breakdown_json,
    fact_audit_json, slop_lint_json, word_count, status, published_at,
    publish_error, force_published, force_published_at, content_collection,
    target_path_prefix, created_at, updated_at
)
SELECT
    id, product_id, scheduled_keyword_id, keyword, title, slug,
    meta_description, content_markdown, content_html, image_url,
    image_local_path, image_alt, tags_json, seo_score, seo_breakdown_json,
    fact_audit_json, slop_lint_json, word_count,
    CASE
        WHEN status = 'draft' AND fact_audit_json LIKE '%"passed":false%' THEN 'human_review'
        ELSE status
    END,
    published_at, publish_error, 0, NULL, 'blog', NULL, created_at, updated_at
FROM articles;

DROP TABLE articles;

ALTER TABLE articles_new RENAME TO articles;

CREATE INDEX IF NOT EXISTS idx_articles_product_id ON articles(product_id);
CREATE INDEX IF NOT EXISTS idx_articles_product_slug ON articles(product_id, slug);

INSERT OR IGNORE INTO article_revisions SELECT * FROM _tmp_article_revisions_0006;
UPDATE improvement_tasks
SET article_id = (
    SELECT t.article_id FROM _tmp_improvement_tasks_0006 t WHERE t.id = improvement_tasks.id
)
WHERE id IN (SELECT id FROM _tmp_improvement_tasks_0006);

DROP TABLE _tmp_article_revisions_0006;
DROP TABLE _tmp_improvement_tasks_0006;
