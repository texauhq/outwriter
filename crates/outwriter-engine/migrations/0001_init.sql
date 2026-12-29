-- OutWriter v1 SQLite schema (Spec Section 5.3)

CREATE TABLE IF NOT EXISTS machine_settings (
    singleton_id INTEGER PRIMARY KEY CHECK (singleton_id = 1) DEFAULT 1,
    scheduler_enabled INTEGER NOT NULL DEFAULT 0,
    max_concurrent_clis INTEGER NOT NULL DEFAULT 2,
    cli_paths_json TEXT NOT NULL DEFAULT '{}',
    vault_mode TEXT NOT NULL DEFAULT 'file' CHECK (vault_mode IN ('keyring', 'file'))
);

INSERT OR IGNORE INTO machine_settings (
    singleton_id,
    scheduler_enabled,
    max_concurrent_clis,
    cli_paths_json,
    vault_mode
) VALUES (1, 0, 2, '{}', 'file');

CREATE TABLE IF NOT EXISTS products (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    website_url TEXT NOT NULL,
    blog_path_prefixes_json TEXT NOT NULL DEFAULT '["/blog/"]',
    language TEXT NOT NULL DEFAULT 'en',
    country TEXT NOT NULL DEFAULT 'US',
    description_md TEXT NOT NULL DEFAULT '',
    brand_color TEXT NOT NULL DEFAULT '#4a3fd6',
    tone_and_style TEXT NOT NULL DEFAULT 'Informative',
    style_sample_articles_json TEXT NOT NULL DEFAULT '[]',
    global_article_instructions TEXT NOT NULL DEFAULT '',
    global_keyword_instructions TEXT NOT NULL DEFAULT '',
    auto_keywords_enabled INTEGER NOT NULL DEFAULT 0,
    auto_publish_enabled INTEGER NOT NULL DEFAULT 0,
    publish_days_json TEXT NOT NULL DEFAULT '["Tue","Fri"]',
    publish_hour_utc INTEGER NOT NULL DEFAULT 7,
    internal_links_count INTEGER NOT NULL DEFAULT 3,
    only_prioritized_links INTEGER NOT NULL DEFAULT 0,
    image_provider TEXT NOT NULL DEFAULT 'deterministic_svg',
    image_style TEXT NOT NULL DEFAULT 'sketch',
    featured_image_style TEXT NOT NULL DEFAULT 'signature',
    custom_image_preset_id TEXT,
    custom_featured_preset_id TEXT,
    toc_enabled INTEGER NOT NULL DEFAULT 1,
    video_enabled INTEGER NOT NULL DEFAULT 0,
    youtube_channel_url TEXT,
    cta_enabled INTEGER NOT NULL DEFAULT 1,
    infographics_enabled INTEGER NOT NULL DEFAULT 1,
    emojis_enabled INTEGER NOT NULL DEFAULT 0,
    mention_similar_products INTEGER NOT NULL DEFAULT 0,
    first_person_enabled INTEGER NOT NULL DEFAULT 0,
    asset_store_config_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS competitors (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    domain TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_competitors_product_id ON competitors(product_id);

CREATE TABLE IF NOT EXISTS target_audiences (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    persona_name TEXT NOT NULL,
    description TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_target_audiences_product_id ON target_audiences(product_id);

CREATE TABLE IF NOT EXISTS knowledge_sources (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    source_type TEXT NOT NULL CHECK (source_type IN ('website', 'link', 'document', 'pasted_text')),
    title TEXT NOT NULL,
    url_or_path TEXT NOT NULL DEFAULT '',
    raw_text TEXT NOT NULL DEFAULT '',
    content_hash TEXT NOT NULL DEFAULT '',
    status TEXT NOT NULL DEFAULT 'queued' CHECK (status IN ('queued', 'processing', 'ready', 'failed')),
    error_message TEXT,
    last_read_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_knowledge_sources_product_id ON knowledge_sources(product_id);

CREATE TABLE IF NOT EXISTS knowledge_facts (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    source_id TEXT REFERENCES knowledge_sources(id) ON DELETE SET NULL,
    category TEXT NOT NULL CHECK (category IN (
        'how_we_work',
        'policies_terms',
        'offer_prices',
        'products_services',
        'credentials_proof',
        'service_area',
        'customers_say',
        'founder',
        'stories'
    )),
    claim_text TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_knowledge_facts_product_id ON knowledge_facts(product_id);
CREATE INDEX IF NOT EXISTS idx_knowledge_facts_product_category ON knowledge_facts(product_id, category);

CREATE VIRTUAL TABLE IF NOT EXISTS knowledge_facts_fts USING fts5(
    claim_text,
    content='knowledge_facts',
    content_rowid='rowid'
);

CREATE TRIGGER IF NOT EXISTS knowledge_facts_ai AFTER INSERT ON knowledge_facts BEGIN
    INSERT INTO knowledge_facts_fts(rowid, claim_text) VALUES (new.rowid, new.claim_text);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_facts_ad AFTER DELETE ON knowledge_facts BEGIN
    INSERT INTO knowledge_facts_fts(knowledge_facts_fts, rowid, claim_text)
    VALUES ('delete', old.rowid, old.claim_text);
END;

CREATE TRIGGER IF NOT EXISTS knowledge_facts_au AFTER UPDATE ON knowledge_facts BEGIN
    INSERT INTO knowledge_facts_fts(knowledge_facts_fts, rowid, claim_text)
    VALUES ('delete', old.rowid, old.claim_text);
    INSERT INTO knowledge_facts_fts(rowid, claim_text) VALUES (new.rowid, new.claim_text);
END;

CREATE TABLE IF NOT EXISTS keywords_storage (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    keyword TEXT NOT NULL,
    search_volume INTEGER,
    demand_tier TEXT NOT NULL DEFAULT 'medium' CHECK (demand_tier IN ('high', 'medium', 'long_tail')),
    difficulty INTEGER NOT NULL DEFAULT 0,
    opportunity_score INTEGER NOT NULL DEFAULT 0,
    volume_source TEXT NOT NULL DEFAULT 'autocomplete_serp' CHECK (volume_source IN ('gsc', 'autocomplete_serp', 'external_api')),
    article_type TEXT NOT NULL DEFAULT 'guide' CHECK (article_type IN ('guide', 'list')),
    article_subtype TEXT NOT NULL DEFAULT 'how_to' CHECK (article_subtype IN (
        'how_to',
        'explainer',
        'comparison',
        'reference',
        'roundup',
        'resources',
        'examples'
    )),
    target_length TEXT NOT NULL DEFAULT 'auto' CHECK (target_length IN (
        'auto',
        'short',
        'medium',
        'long',
        'comprehensive'
    )),
    quality_questions_json TEXT NOT NULL DEFAULT '[]',
    generation_source TEXT NOT NULL DEFAULT 'chat' CHECK (generation_source IN (
        'competitor',
        'audience',
        'playbook',
        'chat',
        'gsc'
    )),
    generation_context TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_keywords_storage_product_id ON keywords_storage(product_id);

CREATE TABLE IF NOT EXISTS scheduled_keywords (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    keyword TEXT NOT NULL,
    search_volume INTEGER,
    demand_tier TEXT NOT NULL DEFAULT 'medium' CHECK (demand_tier IN ('high', 'medium', 'long_tail')),
    difficulty INTEGER NOT NULL DEFAULT 0,
    opportunity_score INTEGER NOT NULL DEFAULT 0,
    volume_source TEXT NOT NULL DEFAULT 'autocomplete_serp' CHECK (volume_source IN ('gsc', 'autocomplete_serp', 'external_api')),
    article_type TEXT NOT NULL DEFAULT 'guide' CHECK (article_type IN ('guide', 'list')),
    article_subtype TEXT NOT NULL DEFAULT 'how_to' CHECK (article_subtype IN (
        'how_to',
        'explainer',
        'comparison',
        'reference',
        'roundup',
        'resources',
        'examples'
    )),
    target_length TEXT NOT NULL DEFAULT 'auto' CHECK (target_length IN (
        'auto',
        'short',
        'medium',
        'long',
        'comprehensive'
    )),
    quality_questions_json TEXT NOT NULL DEFAULT '[]',
    generation_source TEXT NOT NULL DEFAULT 'chat' CHECK (generation_source IN (
        'competitor',
        'audience',
        'playbook',
        'chat',
        'gsc'
    )),
    generation_context TEXT NOT NULL DEFAULT '',
    utc_scheduled_date TEXT NOT NULL,
    slot_index INTEGER NOT NULL CHECK (slot_index >= 0 AND slot_index <= 2),
    quality_answers_json TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL DEFAULT 'scheduled' CHECK (status IN (
        'scheduled',
        'generating',
        'completed',
        'already_live',
        'failed',
        'disabled'
    )),
    article_id TEXT,
    error_message TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS idx_scheduled_keywords_product_date_slot
    ON scheduled_keywords(product_id, utc_scheduled_date, slot_index);

CREATE TABLE IF NOT EXISTS keyword_chat_conversations (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    title TEXT NOT NULL DEFAULT '',
    playbook_id TEXT,
    messages_json TEXT NOT NULL DEFAULT '[]',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_keyword_chat_conversations_product_id
    ON keyword_chat_conversations(product_id);

CREATE TABLE IF NOT EXISTS keyword_chat_messages (
    id TEXT PRIMARY KEY NOT NULL,
    conversation_id TEXT NOT NULL REFERENCES keyword_chat_conversations(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    role TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant', 'tool')),
    content TEXT NOT NULL,
    tool_payload_json TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_keyword_chat_messages_conversation_id
    ON keyword_chat_messages(conversation_id);

CREATE TABLE IF NOT EXISTS link_targets (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    url TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    anchor_texts_json TEXT NOT NULL DEFAULT '[]',
    is_prioritized INTEGER NOT NULL DEFAULT 0,
    is_manual INTEGER NOT NULL DEFAULT 0,
    source_domain TEXT NOT NULL DEFAULT '',
    last_seen_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_link_targets_product_url ON link_targets(product_id, url);

CREATE TABLE IF NOT EXISTS articles (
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
    status TEXT NOT NULL DEFAULT 'draft' CHECK (status IN ('draft', 'ready', 'published', 'publish_failed')),
    published_at TEXT,
    publish_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_articles_product_id ON articles(product_id);
CREATE INDEX IF NOT EXISTS idx_articles_product_slug ON articles(product_id, slug);

CREATE TABLE IF NOT EXISTS article_revisions (
    id TEXT PRIMARY KEY NOT NULL,
    article_id TEXT NOT NULL REFERENCES articles(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    revision_number INTEGER NOT NULL DEFAULT 1,
    reason TEXT NOT NULL DEFAULT '',
    title TEXT NOT NULL,
    meta_description TEXT NOT NULL DEFAULT '',
    content_markdown TEXT NOT NULL,
    seo_score INTEGER NOT NULL DEFAULT 0,
    fact_audit_json TEXT NOT NULL DEFAULT '{}',
    slop_lint_json TEXT NOT NULL DEFAULT '{}',
    created_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_article_revisions_article_id ON article_revisions(article_id);

CREATE TABLE IF NOT EXISTS image_presets (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    preset_kind TEXT NOT NULL CHECK (preset_kind IN ('body', 'cover')),
    name TEXT NOT NULL,
    style_prompt TEXT NOT NULL DEFAULT '',
    svg_layout_template TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_image_presets_product_id ON image_presets(product_id);

CREATE TABLE IF NOT EXISTS gsc_connections (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    property_url TEXT NOT NULL,
    auth_mode TEXT NOT NULL CHECK (auth_mode IN ('oauth', 'service_account')),
    account_email TEXT,
    secret_ref TEXT NOT NULL,
    last_synced_at TEXT,
    last_error TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_gsc_connections_product_id ON gsc_connections(product_id);

CREATE TABLE IF NOT EXISTS gsc_page_metrics (
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    page_url TEXT NOT NULL,
    clicks INTEGER NOT NULL DEFAULT 0,
    impressions INTEGER NOT NULL DEFAULT 0,
    ctr REAL NOT NULL DEFAULT 0.0,
    avg_position REAL NOT NULL DEFAULT 0.0,
    top_queries_json TEXT NOT NULL DEFAULT '[]',
    synced_at TEXT NOT NULL,
    PRIMARY KEY (product_id, page_url)
);

CREATE TABLE IF NOT EXISTS improvement_tasks (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    article_id TEXT REFERENCES articles(id) ON DELETE SET NULL,
    page_url TEXT NOT NULL,
    slug TEXT NOT NULL,
    opportunity_type TEXT NOT NULL CHECK (opportunity_type IN ('striking_distance', 'low_ctr', 'content_decay')),
    projected_clicks INTEGER NOT NULL DEFAULT 0,
    baseline_markdown TEXT,
    rewrite_brief_json TEXT,
    rewritten_markdown TEXT,
    rewritten_title TEXT,
    rewritten_meta TEXT,
    status TEXT NOT NULL DEFAULT 'candidate' CHECK (status IN (
        'candidate',
        'scheduled',
        'awaiting_review',
        'approved_pushed'
    )),
    scheduled_for TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_improvement_tasks_product_id ON improvement_tasks(product_id);

CREATE TABLE IF NOT EXISTS integrations (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    kind TEXT NOT NULL CHECK (kind IN ('outrank_webhook', 'local_markdown', 'wordpress')),
    config_json TEXT NOT NULL DEFAULT '{}',
    secret_ref TEXT,
    handles_updates INTEGER NOT NULL DEFAULT 1,
    is_default INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_integrations_product_id ON integrations(product_id);

CREATE TABLE IF NOT EXISTS ai_citation_questions (
    id TEXT PRIMARY KEY NOT NULL,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    question TEXT NOT NULL,
    persona TEXT,
    enabled INTEGER NOT NULL DEFAULT 1,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ai_citation_questions_product_id ON ai_citation_questions(product_id);

CREATE TABLE IF NOT EXISTS ai_citation_runs (
    id TEXT PRIMARY KEY NOT NULL,
    question_id TEXT NOT NULL REFERENCES ai_citation_questions(id) ON DELETE CASCADE,
    product_id TEXT NOT NULL REFERENCES products(id) ON DELETE CASCADE,
    engine TEXT NOT NULL CHECK (engine IN ('claude', 'codex', 'gemini')),
    named_product INTEGER NOT NULL DEFAULT 0,
    competitors_named_json TEXT NOT NULL DEFAULT '[]',
    cited_urls_json TEXT NOT NULL DEFAULT '[]',
    answer_text TEXT NOT NULL DEFAULT '',
    checked_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_ai_citation_runs_question_id ON ai_citation_runs(question_id);

CREATE TABLE IF NOT EXISTS job_runs (
    id TEXT PRIMARY KEY NOT NULL,
    job_type TEXT NOT NULL,
    product_id TEXT REFERENCES products(id) ON DELETE CASCADE,
    target_id TEXT,
    state TEXT NOT NULL CHECK (state IN ('queued', 'running', 'completed', 'failed', 'cancelled')),
    stage TEXT NOT NULL DEFAULT '',
    started_at TEXT NOT NULL,
    finished_at TEXT,
    error_text TEXT
);

CREATE INDEX IF NOT EXISTS idx_job_runs_product_state ON job_runs(product_id, state);
