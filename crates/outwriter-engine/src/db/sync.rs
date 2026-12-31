use std::cmp::Ordering;
use std::collections::HashSet;
use std::str::FromStr;

use chrono::DateTime;
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, Sqlite, SqlitePool, Transaction};

use crate::db::products::{row_to_competitor, row_to_product, row_to_target_audience};
use crate::models::{
    now_utc_iso, AiCitationQuestion, Article, ArticleStatus, ArticleSubtype, ArticleType,
    Competitor, ContentCollection, DemandTier, FactCategory, ImagePreset, ImagePresetKind,
    Integration, IntegrationKind, KeywordGenerationSource, KeywordRecord, KnowledgeFact,
    KnowledgeSource, KnowledgeSourceStatus, KnowledgeSourceType, LinkTarget, MergeStats, Product,
    ScheduledKeyword, ScheduledKeywordStatus, TargetAudience, TargetLength, VolumeSource,
    WorkspaceBundle,
};
use crate::EngineError;

fn compare_timestamps(a: &str, b: &str) -> Ordering {
    match (
        DateTime::parse_from_rfc3339(a),
        DateTime::parse_from_rfc3339(b),
    ) {
        (Ok(dt_a), Ok(dt_b)) => dt_a.cmp(&dt_b),
        _ => a.cmp(b),
    }
}

fn is_strictly_newer(incoming: &str, existing: &str) -> bool {
    compare_timestamps(incoming, existing) == Ordering::Greater
}

fn row_to_knowledge_source(row: &SqliteRow) -> Result<KnowledgeSource, EngineError> {
    let source_type: String = row.try_get("source_type")?;
    let status: String = row.try_get("status")?;
    Ok(KnowledgeSource {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        source_type: KnowledgeSourceType::from_str(&source_type)?,
        title: row.try_get("title")?,
        url_or_path: row.try_get("url_or_path")?,
        raw_text: row.try_get("raw_text")?,
        content_hash: row.try_get("content_hash")?,
        status: KnowledgeSourceStatus::from_str(&status)?,
        error_message: row.try_get("error_message")?,
        last_read_at: row.try_get("last_read_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_knowledge_fact(row: &SqliteRow) -> Result<KnowledgeFact, EngineError> {
    let category: String = row.try_get("category")?;
    Ok(KnowledgeFact {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        source_id: row.try_get("source_id")?,
        category: FactCategory::from_str(&category)?,
        claim_text: row.try_get("claim_text")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_keyword_record(row: &SqliteRow) -> Result<KeywordRecord, EngineError> {
    let demand_tier: String = row.try_get("demand_tier")?;
    let volume_source: String = row.try_get("volume_source")?;
    let article_type: String = row.try_get("article_type")?;
    let article_subtype: String = row.try_get("article_subtype")?;
    let target_length: String = row.try_get("target_length")?;
    let generation_source: String = row.try_get("generation_source")?;
    Ok(KeywordRecord {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        keyword: row.try_get("keyword")?,
        search_volume: row.try_get("search_volume")?,
        demand_tier: DemandTier::from_str(&demand_tier)?,
        difficulty: row.try_get("difficulty")?,
        opportunity_score: row.try_get("opportunity_score")?,
        volume_source: VolumeSource::from_str(&volume_source)?,
        article_type: ArticleType::from_str(&article_type)?,
        article_subtype: ArticleSubtype::from_str(&article_subtype)?,
        target_length: TargetLength::from_str(&target_length)?,
        quality_questions_json: row.try_get("quality_questions_json")?,
        generation_source: KeywordGenerationSource::from_str(&generation_source)?,
        generation_context: row.try_get("generation_context")?,
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| ContentCollection::from_str(&s).ok())
            .unwrap_or(ContentCollection::Blog),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_scheduled_keyword(row: &SqliteRow) -> Result<ScheduledKeyword, EngineError> {
    let demand_tier: String = row.try_get("demand_tier")?;
    let volume_source: String = row.try_get("volume_source")?;
    let article_type: String = row.try_get("article_type")?;
    let article_subtype: String = row.try_get("article_subtype")?;
    let target_length: String = row.try_get("target_length")?;
    let generation_source: String = row.try_get("generation_source")?;
    let status: String = row.try_get("status")?;
    Ok(ScheduledKeyword {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        keyword: row.try_get("keyword")?,
        search_volume: row.try_get("search_volume")?,
        demand_tier: DemandTier::from_str(&demand_tier)?,
        difficulty: row.try_get("difficulty")?,
        opportunity_score: row.try_get("opportunity_score")?,
        volume_source: VolumeSource::from_str(&volume_source)?,
        article_type: ArticleType::from_str(&article_type)?,
        article_subtype: ArticleSubtype::from_str(&article_subtype)?,
        target_length: TargetLength::from_str(&target_length)?,
        quality_questions_json: row.try_get("quality_questions_json")?,
        generation_source: KeywordGenerationSource::from_str(&generation_source)?,
        generation_context: row.try_get("generation_context")?,
        utc_scheduled_date: row.try_get("utc_scheduled_date")?,
        slot_index: row.try_get("slot_index")?,
        quality_answers_json: row.try_get("quality_answers_json")?,
        status: ScheduledKeywordStatus::from_str(&status)?,
        article_id: row.try_get("article_id")?,
        error_message: row.try_get("error_message")?,
        hold_for_human_review: row
            .try_get::<i64, _>("hold_for_human_review")
            .map(|v| v != 0)
            .unwrap_or(false),
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| ContentCollection::from_str(&s).ok())
            .unwrap_or(ContentCollection::Blog),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_link_target(row: &SqliteRow) -> Result<LinkTarget, EngineError> {
    Ok(LinkTarget {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        url: row.try_get("url")?,
        title: row.try_get("title")?,
        anchor_texts_json: row.try_get("anchor_texts_json")?,
        is_prioritized: row.try_get::<i64, _>("is_prioritized")? != 0,
        is_manual: row.try_get::<i64, _>("is_manual")? != 0,
        source_domain: row.try_get("source_domain")?,
        last_seen_at: row.try_get("last_seen_at")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_image_preset(row: &SqliteRow) -> Result<ImagePreset, EngineError> {
    let preset_kind: String = row.try_get("preset_kind")?;
    Ok(ImagePreset {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        preset_kind: ImagePresetKind::from_str(&preset_kind)?,
        name: row.try_get("name")?,
        style_prompt: row.try_get("style_prompt")?,
        svg_layout_template: row.try_get("svg_layout_template")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_article(row: &SqliteRow) -> Result<Article, EngineError> {
    let status: String = row.try_get("status")?;
    Ok(Article {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        scheduled_keyword_id: row.try_get("scheduled_keyword_id")?,
        keyword: row.try_get("keyword")?,
        title: row.try_get("title")?,
        slug: row.try_get("slug")?,
        meta_description: row.try_get("meta_description")?,
        content_markdown: row.try_get("content_markdown")?,
        content_html: row.try_get("content_html")?,
        image_url: row.try_get("image_url")?,
        image_local_path: row.try_get("image_local_path")?,
        image_alt: row.try_get("image_alt")?,
        tags_json: row.try_get("tags_json")?,
        seo_score: row.try_get("seo_score")?,
        seo_breakdown_json: row.try_get("seo_breakdown_json")?,
        fact_audit_json: row.try_get("fact_audit_json")?,
        slop_lint_json: row.try_get("slop_lint_json")?,
        word_count: row.try_get("word_count")?,
        status: ArticleStatus::from_str(&status)?,
        published_at: row.try_get("published_at")?,
        publish_error: row.try_get("publish_error")?,
        force_published: row
            .try_get::<i64, _>("force_published")
            .map(|v| v != 0)
            .unwrap_or(false),
        force_published_at: row.try_get("force_published_at").unwrap_or(None),
        content_collection: row
            .try_get::<String, _>("content_collection")
            .ok()
            .and_then(|s| ContentCollection::from_str(&s).ok())
            .unwrap_or(ContentCollection::Blog),
        target_path_prefix: row.try_get("target_path_prefix").unwrap_or(None),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_integration(row: &SqliteRow) -> Result<Integration, EngineError> {
    let kind: String = row.try_get("kind")?;
    Ok(Integration {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        name: row.try_get("name")?,
        kind: IntegrationKind::from_str(&kind)?,
        config_json: row.try_get("config_json")?,
        secret_ref: row.try_get("secret_ref")?,
        handles_updates: row.try_get::<i64, _>("handles_updates")? != 0,
        is_default: row.try_get::<i64, _>("is_default")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_ai_citation_question(row: &SqliteRow) -> Result<AiCitationQuestion, EngineError> {
    Ok(AiCitationQuestion {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        question: row.try_get("question")?,
        persona: row.try_get("persona")?,
        enabled: row.try_get::<i64, _>("enabled")? != 0,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub async fn export_workspace(
    pool: &SqlitePool,
    product_id: &str,
) -> Result<WorkspaceBundle, EngineError> {
    let product_row = sqlx::query("SELECT * FROM products WHERE id = ?")
        .bind(product_id)
        .fetch_optional(pool)
        .await?
        .ok_or_else(|| EngineError::NotFound(format!("product not found: {product_id}")))?;
    let product = row_to_product(&product_row)?;

    let competitors = sqlx::query("SELECT * FROM competitors WHERE product_id = ? ORDER BY id ASC")
        .bind(product_id)
        .fetch_all(pool)
        .await?
        .iter()
        .map(row_to_competitor)
        .collect::<Result<Vec<_>, _>>()?;

    let target_audiences =
        sqlx::query("SELECT * FROM target_audiences WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_target_audience)
            .collect::<Result<Vec<_>, _>>()?;

    let knowledge_sources =
        sqlx::query("SELECT * FROM knowledge_sources WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_knowledge_source)
            .collect::<Result<Vec<_>, _>>()?;

    let knowledge_facts =
        sqlx::query("SELECT * FROM knowledge_facts WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_knowledge_fact)
            .collect::<Result<Vec<_>, _>>()?;

    let keywords_storage =
        sqlx::query("SELECT * FROM keywords_storage WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_keyword_record)
            .collect::<Result<Vec<_>, _>>()?;

    let scheduled_keywords =
        sqlx::query("SELECT * FROM scheduled_keywords WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_scheduled_keyword)
            .collect::<Result<Vec<_>, _>>()?;

    let link_targets =
        sqlx::query("SELECT * FROM link_targets WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_link_target)
            .collect::<Result<Vec<_>, _>>()?;

    let image_presets =
        sqlx::query("SELECT * FROM image_presets WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_image_preset)
            .collect::<Result<Vec<_>, _>>()?;

    let articles = sqlx::query("SELECT * FROM articles WHERE product_id = ? ORDER BY id ASC")
        .bind(product_id)
        .fetch_all(pool)
        .await?
        .iter()
        .map(row_to_article)
        .collect::<Result<Vec<_>, _>>()?;

    let integrations =
        sqlx::query("SELECT * FROM integrations WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_integration)
            .collect::<Result<Vec<_>, _>>()?;

    let ai_citation_questions =
        sqlx::query("SELECT * FROM ai_citation_questions WHERE product_id = ? ORDER BY id ASC")
            .bind(product_id)
            .fetch_all(pool)
            .await?
            .iter()
            .map(row_to_ai_citation_question)
            .collect::<Result<Vec<_>, _>>()?;

    Ok(WorkspaceBundle {
        schema_version: 1,
        exported_at: now_utc_iso(),
        product,
        competitors,
        target_audiences,
        knowledge_sources,
        knowledge_facts,
        keywords_storage,
        scheduled_keywords,
        link_targets,
        image_presets,
        articles,
        integrations,
        ai_citation_questions,
    })
}

#[derive(Clone, Copy)]
enum MergeAction {
    Insert,
    Update,
    SkipOlder,
}

fn ensure_matching_product_id(
    entity_kind: &str,
    entity_id: &str,
    actual_product_id: &str,
    expected_product_id: &str,
) -> Result<(), EngineError> {
    if actual_product_id != expected_product_id {
        return Err(EngineError::Validation(format!(
            "{entity_kind} '{entity_id}' has product_id '{actual_product_id}', expected bundle product_id '{expected_product_id}'"
        )));
    }
    Ok(())
}

fn validate_bundle(bundle: &WorkspaceBundle) -> Result<(), EngineError> {
    let expected_pid = bundle.product.id.as_str();
    if expected_pid.trim().is_empty() {
        return Err(EngineError::Validation(
            "bundle product.id must not be empty".to_string(),
        ));
    }

    for item in &bundle.competitors {
        ensure_matching_product_id("competitor", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.target_audiences {
        ensure_matching_product_id("target_audience", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.knowledge_sources {
        ensure_matching_product_id("knowledge_source", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.knowledge_facts {
        ensure_matching_product_id("knowledge_fact", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.keywords_storage {
        ensure_matching_product_id("keyword_record", &item.id, &item.product_id, expected_pid)?;
    }

    let mut seen_slots = HashSet::with_capacity(bundle.scheduled_keywords.len());
    for item in &bundle.scheduled_keywords {
        ensure_matching_product_id(
            "scheduled_keyword",
            &item.id,
            &item.product_id,
            expected_pid,
        )?;
        if !(0..=2).contains(&item.slot_index) {
            return Err(EngineError::Validation(format!(
                "scheduled_keyword '{}' has invalid slot_index {} (expected 0..=2)",
                item.id, item.slot_index
            )));
        }
        if !seen_slots.insert((item.utc_scheduled_date.as_str(), item.slot_index)) {
            return Err(EngineError::Validation(format!(
                "bundle contains duplicate scheduled_keyword slot ({}, {})",
                item.utc_scheduled_date, item.slot_index
            )));
        }
    }

    for item in &bundle.link_targets {
        ensure_matching_product_id("link_target", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.image_presets {
        ensure_matching_product_id("image_preset", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.articles {
        ensure_matching_product_id("article", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.integrations {
        ensure_matching_product_id("integration", &item.id, &item.product_id, expected_pid)?;
    }
    for item in &bundle.ai_citation_questions {
        ensure_matching_product_id(
            "ai_citation_question",
            &item.id,
            &item.product_id,
            expected_pid,
        )?;
    }

    Ok(())
}

async fn decide_merge_action(
    tx: &mut Transaction<'_, Sqlite>,
    table: &str,
    id: &str,
    incoming_updated_at: &str,
) -> Result<MergeAction, EngineError> {
    let query = format!("SELECT updated_at FROM {table} WHERE id = ?");
    let existing: Option<(String,)> = sqlx::query_as(&query)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;

    match existing {
        None => Ok(MergeAction::Insert),
        Some((existing_ts,)) => {
            if is_strictly_newer(incoming_updated_at, &existing_ts) {
                Ok(MergeAction::Update)
            } else {
                Ok(MergeAction::SkipOlder)
            }
        }
    }
}

async fn decide_child_merge_action(
    tx: &mut Transaction<'_, Sqlite>,
    table: &str,
    id: &str,
    expected_product_id: &str,
    incoming_updated_at: &str,
) -> Result<MergeAction, EngineError> {
    let query = format!("SELECT product_id, updated_at FROM {table} WHERE id = ?");
    let existing: Option<(String, String)> = sqlx::query_as(&query)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;

    match existing {
        None => Ok(MergeAction::Insert),
        Some((existing_product_id, existing_ts)) => {
            if existing_product_id != expected_product_id {
                return Err(EngineError::Validation(format!(
                    "{table} '{id}' already belongs to product '{existing_product_id}', cannot import under '{expected_product_id}'"
                )));
            }
            if is_strictly_newer(incoming_updated_at, &existing_ts) {
                Ok(MergeAction::Update)
            } else {
                Ok(MergeAction::SkipOlder)
            }
        }
    }
}

async fn row_exists(
    tx: &mut Transaction<'_, Sqlite>,
    table: &str,
    id: &str,
) -> Result<bool, EngineError> {
    let query = format!("SELECT 1 FROM {table} WHERE id = ? LIMIT 1");
    let found: Option<(i64,)> = sqlx::query_as(&query)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
    Ok(found.is_some())
}

async fn merge_product(
    tx: &mut Transaction<'_, Sqlite>,
    product: &Product,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_merge_action(tx, "products", &product.id, &product.updated_at).await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO products (
            id, name, website_url, blog_path_prefixes_json, language, country,
            description_md, brand_color, design_md, design_tokens_json, tone_and_style, style_sample_articles_json,
            global_article_instructions, global_keyword_instructions,
            auto_keywords_enabled, auto_publish_enabled, publish_days_json,
            publish_hour_utc, internal_links_count, only_prioritized_links,
            image_provider, image_style, featured_image_style,
            custom_image_preset_id, custom_featured_preset_id,
            toc_enabled, video_enabled, youtube_channel_url, cta_enabled,
            infographics_enabled, emojis_enabled, mention_similar_products,
            first_person_enabled, asset_store_config_json, created_at, updated_at
        ) VALUES (
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
        )
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            website_url = excluded.website_url,
            blog_path_prefixes_json = excluded.blog_path_prefixes_json,
            language = excluded.language,
            country = excluded.country,
            description_md = excluded.description_md,
            brand_color = excluded.brand_color,
            design_md = excluded.design_md,
            design_tokens_json = excluded.design_tokens_json,
            tone_and_style = excluded.tone_and_style,
            style_sample_articles_json = excluded.style_sample_articles_json,
            global_article_instructions = excluded.global_article_instructions,
            global_keyword_instructions = excluded.global_keyword_instructions,
            auto_keywords_enabled = excluded.auto_keywords_enabled,
            auto_publish_enabled = excluded.auto_publish_enabled,
            publish_days_json = excluded.publish_days_json,
            publish_hour_utc = excluded.publish_hour_utc,
            internal_links_count = excluded.internal_links_count,
            only_prioritized_links = excluded.only_prioritized_links,
            image_provider = excluded.image_provider,
            image_style = excluded.image_style,
            featured_image_style = excluded.featured_image_style,
            custom_image_preset_id = excluded.custom_image_preset_id,
            custom_featured_preset_id = excluded.custom_featured_preset_id,
            toc_enabled = excluded.toc_enabled,
            video_enabled = excluded.video_enabled,
            youtube_channel_url = excluded.youtube_channel_url,
            cta_enabled = excluded.cta_enabled,
            infographics_enabled = excluded.infographics_enabled,
            emojis_enabled = excluded.emojis_enabled,
            mention_similar_products = excluded.mention_similar_products,
            first_person_enabled = excluded.first_person_enabled,
            asset_store_config_json = excluded.asset_store_config_json,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&product.id)
    .bind(&product.name)
    .bind(&product.website_url)
    .bind(&product.blog_path_prefixes_json)
    .bind(&product.language)
    .bind(&product.country)
    .bind(&product.description_md)
    .bind(&product.brand_color)
    .bind(&product.design_md)
    .bind(&product.design_tokens_json)
    .bind(&product.tone_and_style)
    .bind(&product.style_sample_articles_json)
    .bind(&product.global_article_instructions)
    .bind(&product.global_keyword_instructions)
    .bind(i64::from(product.auto_keywords_enabled))
    .bind(i64::from(product.auto_publish_enabled))
    .bind(&product.publish_days_json)
    .bind(product.publish_hour_utc)
    .bind(product.internal_links_count)
    .bind(i64::from(product.only_prioritized_links))
    .bind(&product.image_provider)
    .bind(&product.image_style)
    .bind(&product.featured_image_style)
    .bind(&product.custom_image_preset_id)
    .bind(&product.custom_featured_preset_id)
    .bind(i64::from(product.toc_enabled))
    .bind(i64::from(product.video_enabled))
    .bind(&product.youtube_channel_url)
    .bind(i64::from(product.cta_enabled))
    .bind(i64::from(product.infographics_enabled))
    .bind(i64::from(product.emojis_enabled))
    .bind(i64::from(product.mention_similar_products))
    .bind(i64::from(product.first_person_enabled))
    .bind(&product.asset_store_config_json)
    .bind(&product.created_at)
    .bind(&product.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_competitor(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &Competitor,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "competitors",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO competitors (id, product_id, name, domain, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            name = excluded.name,
            domain = excluded.domain,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.name)
    .bind(&item.domain)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_target_audience(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &TargetAudience,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "target_audiences",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO target_audiences (
            id, product_id, persona_name, description, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            persona_name = excluded.persona_name,
            description = excluded.description,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.persona_name)
    .bind(&item.description)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_knowledge_source(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &KnowledgeSource,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "knowledge_sources",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO knowledge_sources (
            id, product_id, source_type, title, url_or_path, raw_text,
            content_hash, status, error_message, last_read_at, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            source_type = excluded.source_type,
            title = excluded.title,
            url_or_path = excluded.url_or_path,
            raw_text = excluded.raw_text,
            content_hash = excluded.content_hash,
            status = excluded.status,
            error_message = excluded.error_message,
            last_read_at = excluded.last_read_at,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(item.source_type.as_str())
    .bind(&item.title)
    .bind(&item.url_or_path)
    .bind(&item.raw_text)
    .bind(&item.content_hash)
    .bind(item.status.as_str())
    .bind(&item.error_message)
    .bind(&item.last_read_at)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_knowledge_fact(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &KnowledgeFact,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "knowledge_facts",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    let resolved_source_id = match &item.source_id {
        Some(sid) if row_exists(tx, "knowledge_sources", sid).await? => Some(sid.as_str()),
        _ => None,
    };

    sqlx::query(
        "INSERT INTO knowledge_facts (
            id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            source_id = excluded.source_id,
            category = excluded.category,
            claim_text = excluded.claim_text,
            enabled = excluded.enabled,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(resolved_source_id)
    .bind(item.category.as_str())
    .bind(&item.claim_text)
    .bind(i64::from(item.enabled))
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_keyword_record(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &KeywordRecord,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "keywords_storage",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO keywords_storage (
            id, product_id, keyword, search_volume, demand_tier, difficulty,
            opportunity_score, volume_source, article_type, article_subtype,
            target_length, quality_questions_json, generation_source,
            generation_context, content_collection, target_path_prefix,
            created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            keyword = excluded.keyword,
            search_volume = excluded.search_volume,
            demand_tier = excluded.demand_tier,
            difficulty = excluded.difficulty,
            opportunity_score = excluded.opportunity_score,
            volume_source = excluded.volume_source,
            article_type = excluded.article_type,
            article_subtype = excluded.article_subtype,
            target_length = excluded.target_length,
            quality_questions_json = excluded.quality_questions_json,
            generation_source = excluded.generation_source,
            generation_context = excluded.generation_context,
            content_collection = excluded.content_collection,
            target_path_prefix = excluded.target_path_prefix,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.keyword)
    .bind(item.search_volume)
    .bind(item.demand_tier.as_str())
    .bind(item.difficulty)
    .bind(item.opportunity_score)
    .bind(item.volume_source.as_str())
    .bind(item.article_type.as_str())
    .bind(item.article_subtype.as_str())
    .bind(item.target_length.as_str())
    .bind(&item.quality_questions_json)
    .bind(item.generation_source.as_str())
    .bind(&item.generation_context)
    .bind(item.content_collection.as_str())
    .bind(&item.target_path_prefix)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

enum ScheduledCandidateKind {
    Insert,
    Update {
        orig_date: String,
        orig_slot: i64,
        was_parked: bool,
    },
}

async fn upsert_scheduled_keyword_row(
    tx: &mut Transaction<'_, Sqlite>,
    item: &ScheduledKeyword,
) -> Result<(), EngineError> {
    sqlx::query(
        "INSERT INTO scheduled_keywords (
            id, product_id, keyword, search_volume, demand_tier, difficulty,
            opportunity_score, volume_source, article_type, article_subtype,
            target_length, quality_questions_json, generation_source,
            generation_context, utc_scheduled_date, slot_index,
            quality_answers_json, status, article_id, error_message,
            hold_for_human_review, content_collection, target_path_prefix,
            created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            keyword = excluded.keyword,
            search_volume = excluded.search_volume,
            demand_tier = excluded.demand_tier,
            difficulty = excluded.difficulty,
            opportunity_score = excluded.opportunity_score,
            volume_source = excluded.volume_source,
            article_type = excluded.article_type,
            article_subtype = excluded.article_subtype,
            target_length = excluded.target_length,
            quality_questions_json = excluded.quality_questions_json,
            generation_source = excluded.generation_source,
            generation_context = excluded.generation_context,
            utc_scheduled_date = excluded.utc_scheduled_date,
            slot_index = excluded.slot_index,
            quality_answers_json = excluded.quality_answers_json,
            status = excluded.status,
            article_id = excluded.article_id,
            error_message = excluded.error_message,
            hold_for_human_review = excluded.hold_for_human_review,
            content_collection = excluded.content_collection,
            target_path_prefix = excluded.target_path_prefix,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.keyword)
    .bind(item.search_volume)
    .bind(item.demand_tier.as_str())
    .bind(item.difficulty)
    .bind(item.opportunity_score)
    .bind(item.volume_source.as_str())
    .bind(item.article_type.as_str())
    .bind(item.article_subtype.as_str())
    .bind(item.target_length.as_str())
    .bind(&item.quality_questions_json)
    .bind(item.generation_source.as_str())
    .bind(&item.generation_context)
    .bind(&item.utc_scheduled_date)
    .bind(item.slot_index)
    .bind(&item.quality_answers_json)
    .bind(item.status.as_str())
    .bind(&item.article_id)
    .bind(&item.error_message)
    .bind(i64::from(item.hold_for_human_review))
    .bind(item.content_collection.as_str())
    .bind(&item.target_path_prefix)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn merge_scheduled_keywords_batch(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    items: &[ScheduledKeyword],
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let mut candidates: Vec<(&ScheduledKeyword, ScheduledCandidateKind)> =
        Vec::with_capacity(items.len());

    // Classify incoming scheduled keywords against existing local rows first,
    // and pre-vacate updating rows that are moving slots using UPDATE (never DELETE)
    // so ON DELETE SET NULL on articles.scheduled_keyword_id is never triggered.
    for item in items {
        let existing: Option<(String, String, i64, String)> = sqlx::query_as(
            "SELECT product_id, utc_scheduled_date, slot_index, updated_at
             FROM scheduled_keywords WHERE id = ?",
        )
        .bind(&item.id)
        .fetch_optional(&mut **tx)
        .await?;

        match existing {
            None => {
                candidates.push((item, ScheduledCandidateKind::Insert));
            }
            Some((existing_pid, orig_date, orig_slot, existing_ts)) => {
                if existing_pid != expected_product_id {
                    return Err(EngineError::Validation(format!(
                        "scheduled_keywords '{}' already belongs to product '{existing_pid}', cannot import under '{expected_product_id}'",
                        item.id
                    )));
                }
                if !is_strictly_newer(&item.updated_at, &existing_ts) {
                    stats.skipped_older += 1;
                    continue;
                }

                let is_moving_slot = orig_date != item.utc_scheduled_date || orig_slot != item.slot_index;
                if is_moving_slot {
                    let sentinel_date = format!("__vacating__:{}", item.id);
                    sqlx::query(
                        "UPDATE scheduled_keywords SET utc_scheduled_date = ? WHERE id = ?",
                    )
                    .bind(&sentinel_date)
                    .bind(&item.id)
                    .execute(&mut **tx)
                    .await?;
                }

                candidates.push((
                    item,
                    ScheduledCandidateKind::Update {
                        orig_date,
                        orig_slot,
                        was_parked: is_moving_slot,
                    },
                ));
            }
        }
    }

    // Apply newest candidates first so genuine cross-machine slot collisions resolve deterministically.
    candidates.sort_by(|(a, _), (b, _)| {
        compare_timestamps(&b.updated_at, &a.updated_at).then_with(|| a.id.cmp(&b.id))
    });

    for (item, kind) in candidates {
        let slot_occupant: Option<(String, String)> = sqlx::query_as(
            "SELECT id, updated_at FROM scheduled_keywords
             WHERE product_id = ? AND utc_scheduled_date = ? AND slot_index = ? AND id != ?",
        )
        .bind(&item.product_id)
        .bind(&item.utc_scheduled_date)
        .bind(item.slot_index)
        .bind(&item.id)
        .fetch_optional(&mut **tx)
        .await?;

        if let Some((other_id, other_updated_at)) = slot_occupant {
            if is_strictly_newer(&item.updated_at, &other_updated_at) {
                sqlx::query("DELETE FROM scheduled_keywords WHERE id = ?")
                    .bind(&other_id)
                    .execute(&mut **tx)
                    .await?;
                upsert_scheduled_keyword_row(tx, item).await?;
                stats.updated += 1;
            } else {
                if let ScheduledCandidateKind::Update {
                    orig_date,
                    orig_slot,
                    was_parked: true,
                } = kind
                {
                    let orig_taken: Option<(i64,)> = sqlx::query_as(
                        "SELECT 1 FROM scheduled_keywords
                         WHERE product_id = ? AND utc_scheduled_date = ? AND slot_index = ? AND id != ?
                         LIMIT 1",
                    )
                    .bind(&item.product_id)
                    .bind(&orig_date)
                    .bind(orig_slot)
                    .bind(&item.id)
                    .fetch_optional(&mut **tx)
                    .await?;

                    if orig_taken.is_none() {
                        sqlx::query(
                            "UPDATE scheduled_keywords
                             SET utc_scheduled_date = ?, slot_index = ?
                             WHERE id = ?",
                        )
                        .bind(&orig_date)
                        .bind(orig_slot)
                        .bind(&item.id)
                        .execute(&mut **tx)
                        .await?;
                    } else {
                        sqlx::query("DELETE FROM scheduled_keywords WHERE id = ?")
                            .bind(&item.id)
                            .execute(&mut **tx)
                            .await?;
                    }
                }
                stats.skipped_older += 1;
            }
        } else {
            upsert_scheduled_keyword_row(tx, item).await?;
            match kind {
                ScheduledCandidateKind::Insert => stats.inserted += 1,
                ScheduledCandidateKind::Update { .. } => stats.updated += 1,
            }
        }
    }

    Ok(())
}

async fn merge_link_target(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &LinkTarget,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "link_targets",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO link_targets (
            id, product_id, url, title, anchor_texts_json, is_prioritized,
            is_manual, source_domain, last_seen_at, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            url = excluded.url,
            title = excluded.title,
            anchor_texts_json = excluded.anchor_texts_json,
            is_prioritized = excluded.is_prioritized,
            is_manual = excluded.is_manual,
            source_domain = excluded.source_domain,
            last_seen_at = excluded.last_seen_at,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.url)
    .bind(&item.title)
    .bind(&item.anchor_texts_json)
    .bind(i64::from(item.is_prioritized))
    .bind(i64::from(item.is_manual))
    .bind(&item.source_domain)
    .bind(&item.last_seen_at)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_image_preset(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &ImagePreset,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "image_presets",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO image_presets (
            id, product_id, preset_kind, name, style_prompt, svg_layout_template,
            created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            preset_kind = excluded.preset_kind,
            name = excluded.name,
            style_prompt = excluded.style_prompt,
            svg_layout_template = excluded.svg_layout_template,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(item.preset_kind.as_str())
    .bind(&item.name)
    .bind(&item.style_prompt)
    .bind(&item.svg_layout_template)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_article(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &Article,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "articles",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    let resolved_scheduled_id = match &item.scheduled_keyword_id {
        Some(sk_id) if row_exists(tx, "scheduled_keywords", sk_id).await? => Some(sk_id.as_str()),
        _ => None,
    };

    sqlx::query(
        "INSERT INTO articles (
            id, product_id, scheduled_keyword_id, keyword, title, slug,
            meta_description, content_markdown, content_html, image_url,
            image_local_path, image_alt, tags_json, seo_score, seo_breakdown_json,
            fact_audit_json, slop_lint_json, word_count, status, published_at,
            publish_error, force_published, force_published_at, content_collection,
            target_path_prefix, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            scheduled_keyword_id = excluded.scheduled_keyword_id,
            keyword = excluded.keyword,
            title = excluded.title,
            slug = excluded.slug,
            meta_description = excluded.meta_description,
            content_markdown = excluded.content_markdown,
            content_html = excluded.content_html,
            image_url = excluded.image_url,
            image_local_path = excluded.image_local_path,
            image_alt = excluded.image_alt,
            tags_json = excluded.tags_json,
            seo_score = excluded.seo_score,
            seo_breakdown_json = excluded.seo_breakdown_json,
            fact_audit_json = excluded.fact_audit_json,
            slop_lint_json = excluded.slop_lint_json,
            word_count = excluded.word_count,
            status = excluded.status,
            published_at = excluded.published_at,
            publish_error = excluded.publish_error,
            force_published = excluded.force_published,
            force_published_at = excluded.force_published_at,
            content_collection = excluded.content_collection,
            target_path_prefix = excluded.target_path_prefix,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(resolved_scheduled_id)
    .bind(&item.keyword)
    .bind(&item.title)
    .bind(&item.slug)
    .bind(&item.meta_description)
    .bind(&item.content_markdown)
    .bind(&item.content_html)
    .bind(&item.image_url)
    .bind(&item.image_local_path)
    .bind(&item.image_alt)
    .bind(&item.tags_json)
    .bind(item.seo_score)
    .bind(&item.seo_breakdown_json)
    .bind(&item.fact_audit_json)
    .bind(&item.slop_lint_json)
    .bind(item.word_count)
    .bind(item.status.as_str())
    .bind(&item.published_at)
    .bind(&item.publish_error)
    .bind(i64::from(item.force_published))
    .bind(&item.force_published_at)
    .bind(item.content_collection.as_str())
    .bind(&item.target_path_prefix)
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_integration(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &Integration,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "integrations",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO integrations (
            id, product_id, name, kind, config_json, secret_ref,
            handles_updates, is_default, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            name = excluded.name,
            kind = excluded.kind,
            config_json = excluded.config_json,
            secret_ref = excluded.secret_ref,
            handles_updates = excluded.handles_updates,
            is_default = excluded.is_default,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.name)
    .bind(item.kind.as_str())
    .bind(&item.config_json)
    .bind(&item.secret_ref)
    .bind(i64::from(item.handles_updates))
    .bind(i64::from(item.is_default))
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

async fn merge_ai_citation_question(
    tx: &mut Transaction<'_, Sqlite>,
    expected_product_id: &str,
    item: &AiCitationQuestion,
    stats: &mut MergeStats,
) -> Result<(), EngineError> {
    let action = decide_child_merge_action(
        tx,
        "ai_citation_questions",
        &item.id,
        expected_product_id,
        &item.updated_at,
    )
    .await?;
    if matches!(action, MergeAction::SkipOlder) {
        stats.skipped_older += 1;
        return Ok(());
    }

    sqlx::query(
        "INSERT INTO ai_citation_questions (
            id, product_id, question, persona, enabled, created_at, updated_at
         ) VALUES (?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(id) DO UPDATE SET
            product_id = excluded.product_id,
            question = excluded.question,
            persona = excluded.persona,
            enabled = excluded.enabled,
            created_at = excluded.created_at,
            updated_at = excluded.updated_at",
    )
    .bind(&item.id)
    .bind(&item.product_id)
    .bind(&item.question)
    .bind(&item.persona)
    .bind(i64::from(item.enabled))
    .bind(&item.created_at)
    .bind(&item.updated_at)
    .execute(&mut **tx)
    .await?;

    match action {
        MergeAction::Insert => stats.inserted += 1,
        MergeAction::Update => stats.updated += 1,
        MergeAction::SkipOlder => {}
    }
    Ok(())
}

pub async fn import_workspace(
    pool: &SqlitePool,
    bundle: &WorkspaceBundle,
) -> Result<MergeStats, EngineError> {
    let mut tx = pool.begin().await?;
    validate_bundle(bundle)?;

    let expected_pid = bundle.product.id.as_str();
    let mut stats = MergeStats::default();

    merge_product(&mut tx, &bundle.product, &mut stats).await?;

    for item in &bundle.competitors {
        merge_competitor(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.target_audiences {
        merge_target_audience(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.knowledge_sources {
        merge_knowledge_source(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.knowledge_facts {
        merge_knowledge_fact(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.keywords_storage {
        merge_keyword_record(&mut tx, expected_pid, item, &mut stats).await?;
    }

    merge_scheduled_keywords_batch(&mut tx, expected_pid, &bundle.scheduled_keywords, &mut stats)
        .await?;

    for item in &bundle.link_targets {
        merge_link_target(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.image_presets {
        merge_image_preset(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.articles {
        merge_article(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.integrations {
        merge_integration(&mut tx, expected_pid, item, &mut stats).await?;
    }
    for item in &bundle.ai_citation_questions {
        merge_ai_citation_question(&mut tx, expected_pid, item, &mut stats).await?;
    }

    tx.commit().await?;
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::ProductRepo;
    use crate::models::new_uuid_v7;

    #[tokio::test]
    async fn import_preserves_newer_local_rows_and_keeps_scheduler_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&dir.path().join("test.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let mut prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        prod.brand_color = "#4a3fd6".into();
        prod.updated_at = "2026-12-28T12:00:00Z".into();
        repo.upsert(&prod).await.unwrap();

        let mut older_bundle = export_workspace(&pool, &prod.id).await.unwrap();
        older_bundle.product.brand_color = "#000000".into();
        older_bundle.product.updated_at = "2026-12-27T00:00:00Z".into();

        let stats = import_workspace(&pool, &older_bundle).await.unwrap();
        assert_eq!(stats.skipped_older, 1);
        assert_eq!(repo.get(&prod.id).await.unwrap().brand_color, "#4a3fd6");
        assert!(!repo.get_machine_settings().await.unwrap().scheduler_enabled);
    }

    #[tokio::test]
    async fn export_and_import_roundtrips_all_child_entities_updates_older_and_never_exports_machine_settings() {
        let dir = tempfile::tempdir().unwrap();
        let source_pool = crate::db::init_pool(&dir.path().join("machine_a.db"))
            .await
            .unwrap();
        let source_repo = ProductRepo::new(source_pool.clone());

        // Enable scheduler on Machine A — must NEVER leak into exported JSON or Machine B.
        source_repo.set_scheduler_enabled(true).await.unwrap();

        let mut prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        prod.created_at = "2026-12-28T10:00:00Z".into();
        prod.updated_at = "2026-12-28T10:00:00.500Z".into();
        source_repo.upsert(&prod).await.unwrap();

        let ts = "2026-12-28T10:00:00Z".to_string();
        let comp = Competitor {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            name: "Clearbit".into(),
            domain: "clearbit.com".into(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let aud = TargetAudience {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            persona_name: "GTM Engineers".into(),
            description: "Build enrichment workflows".into(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let ksource = KnowledgeSource {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            source_type: KnowledgeSourceType::Website,
            title: "Pricing Page".into(),
            url_or_path: "https://acmeapi.example/pricing".into(),
            raw_text: "1 credit per lookup".into(),
            content_hash: "sha256:abc".into(),
            status: KnowledgeSourceStatus::Ready,
            error_message: None,
            last_read_at: Some(ts.clone()),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let kfact = KnowledgeFact {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            source_id: Some(ksource.id.clone()),
            category: FactCategory::OfferPrices,
            claim_text: "Company enrichment costs 1 credit per call.".into(),
            enabled: true,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let kw = KeywordRecord {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            keyword: "clearbit alternatives".into(),
            search_volume: Some(1200),
            demand_tier: DemandTier::High,
            difficulty: 34,
            opportunity_score: 82,
            volume_source: VolumeSource::AutocompleteSerp,
            article_type: ArticleType::List,
            article_subtype: ArticleSubtype::Roundup,
            target_length: TargetLength::Long,
            quality_questions_json: "[]".into(),
            generation_source: KeywordGenerationSource::Playbook,
            generation_context: "alternatives".into(),
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let sched = ScheduledKeyword {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            keyword: "contact enrichment api".into(),
            search_volume: Some(880),
            demand_tier: DemandTier::Medium,
            difficulty: 28,
            opportunity_score: 86,
            volume_source: VolumeSource::AutocompleteSerp,
            article_type: ArticleType::Guide,
            article_subtype: ArticleSubtype::HowTo,
            target_length: TargetLength::Auto,
            quality_questions_json: "[]".into(),
            generation_source: KeywordGenerationSource::Chat,
            generation_context: "".into(),
            utc_scheduled_date: "2027-01-05".into(),
            slot_index: 0,
            quality_answers_json: "{}".into(),
            status: ScheduledKeywordStatus::Scheduled,
            article_id: None,
            error_message: None,
            hold_for_human_review: false,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let link = LinkTarget {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            url: "https://acmeapi.example/docs/company-enrichment".into(),
            title: "Company Enrichment Docs".into(),
            anchor_texts_json: r#"["company enrichment API"]"#.into(),
            is_prioritized: true,
            is_manual: false,
            source_domain: "acmeapi.example".into(),
            last_seen_at: Some(ts.clone()),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let preset = ImagePreset {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            preset_kind: ImagePresetKind::Cover,
            name: "AcmeAPI Blueprint".into(),
            style_prompt: "Clean technical blueprint".into(),
            svg_layout_template: "blueprint".into(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let article = Article {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            scheduled_keyword_id: Some(sched.id.clone()),
            keyword: "contact enrichment api".into(),
            title: "Contact Enrichment API Guide".into(),
            slug: "contact-enrichment-api".into(),
            meta_description: "How to choose and integrate a contact enrichment API.".into(),
            content_markdown: "## Overview\n\nContent.".into(),
            content_html: "<h2>Overview</h2><p>Content.</p>".into(),
            image_url: Some("https://assets.acmeapi.example/blog/cover.webp".into()),
            image_local_path: None,
            image_alt: "Contact enrichment diagram".into(),
            tags_json: r#"["api","gtm"]"#.into(),
            seo_score: 92,
            seo_breakdown_json: "{}".into(),
            fact_audit_json: "{}".into(),
            slop_lint_json: "{}".into(),
            word_count: 1650,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let integration = Integration {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            name: "AcmeAPI Production Webhook".into(),
            kind: IntegrationKind::OutrankWebhook,
            config_json: r#"{"endpoint":"https://acmeapi.example/api/outrank"}"#.into(),
            secret_ref: Some("outrank_webhook_acmeapi".into()),
            handles_updates: true,
            is_default: true,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let question = AiCitationQuestion {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            question: "What is the best B2B contact enrichment API?".into(),
            persona: Some("GTM Engineer".into()),
            enabled: true,
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };

        let seed_bundle = WorkspaceBundle {
            schema_version: 1,
            exported_at: ts.clone(),
            product: prod.clone(),
            competitors: vec![comp.clone()],
            target_audiences: vec![aud.clone()],
            knowledge_sources: vec![ksource.clone()],
            knowledge_facts: vec![kfact.clone()],
            keywords_storage: vec![kw.clone()],
            scheduled_keywords: vec![sched.clone()],
            link_targets: vec![link.clone()],
            image_presets: vec![preset.clone()],
            articles: vec![article.clone()],
            integrations: vec![integration.clone()],
            ai_citation_questions: vec![question.clone()],
        };

        // Import children into Machine A
        let seed_stats = import_workspace(&source_pool, &seed_bundle).await.unwrap();
        assert_eq!(seed_stats.inserted, 11);
        assert_eq!(seed_stats.skipped_older, 1); // product had equal updated_at

        // Export from Machine A and verify JSON contains zero machine_settings
        let exported = export_workspace(&source_pool, &prod.id).await.unwrap();
        let json = serde_json::to_string_pretty(&exported).unwrap();
        assert!(!json.contains("scheduler_enabled"));
        assert!(!json.contains("machine_settings"));
        assert_eq!(
            exported.integrations[0].secret_ref.as_deref(),
            Some("outrank_webhook_acmeapi")
        );

        // Import onto fresh Machine B -> all 12 entities inserted, scheduler stays false
        let dest_pool = crate::db::init_pool(&dir.path().join("machine_b.db"))
            .await
            .unwrap();
        let dest_repo = ProductRepo::new(dest_pool.clone());
        let first_import = import_workspace(&dest_pool, &exported).await.unwrap();
        assert_eq!(first_import.inserted, 12);
        assert_eq!(first_import.updated, 0);
        assert_eq!(first_import.skipped_older, 0);
        assert!(!dest_repo.get_machine_settings().await.unwrap().scheduler_enabled);

        // Re-importing identical timestamps skips all 12 rows
        let duplicate_import = import_workspace(&dest_pool, &exported).await.unwrap();
        assert_eq!(duplicate_import.inserted, 0);
        assert_eq!(duplicate_import.updated, 0);
        assert_eq!(duplicate_import.skipped_older, 12);

        // Importing a bundle with fractional-second newer updated_at updates the row
        // Note: "2026-12-28T10:00:00Z" < "2026-12-28T10:00:00.250Z" chronologically,
        // even though 'Z' > '.' in raw ASCII!
        let mut newer = exported.clone();
        newer.articles[0].title = "Updated Title With Fractional Millis".into();
        newer.articles[0].updated_at = "2026-12-28T10:00:00.250Z".into();
        let newer_stats = import_workspace(&dest_pool, &newer).await.unwrap();
        assert_eq!(newer_stats.updated, 1);
        assert_eq!(newer_stats.skipped_older, 11);

        let re_exported = export_workspace(&dest_pool, &prod.id).await.unwrap();
        assert_eq!(
            re_exported.articles[0].title,
            "Updated Title With Fractional Millis"
        );

        // Slot collision test: different scheduled_keyword ID on same (product, date, slot)
        // Older incoming slot occupant is skipped; newer incoming slot occupant replaces older.
        let mut older_slot_bundle = re_exported.clone();
        older_slot_bundle.scheduled_keywords[0].id = new_uuid_v7();
        older_slot_bundle.scheduled_keywords[0].keyword = "older conflicting slot".into();
        older_slot_bundle.scheduled_keywords[0].updated_at = "2026-12-27T00:00:00Z".into();
        let older_slot_stats = import_workspace(&dest_pool, &older_slot_bundle)
            .await
            .unwrap();
        assert_eq!(older_slot_stats.updated, 0);
        assert_eq!(older_slot_stats.skipped_older, 12);

        let mut newer_slot_bundle = re_exported.clone();
        let replacement_id = new_uuid_v7();
        newer_slot_bundle.scheduled_keywords[0].id = replacement_id.clone();
        newer_slot_bundle.scheduled_keywords[0].keyword = "newer winning slot".into();
        newer_slot_bundle.scheduled_keywords[0].updated_at = "2026-12-29T00:00:00Z".into();
        let newer_slot_stats = import_workspace(&dest_pool, &newer_slot_bundle)
            .await
            .unwrap();
        assert_eq!(newer_slot_stats.updated, 1);
        let after_collision = export_workspace(&dest_pool, &prod.id).await.unwrap();
        assert_eq!(after_collision.scheduled_keywords[0].id, replacement_id);
        assert_eq!(
            after_collision.scheduled_keywords[0].keyword,
            "newer winning slot"
        );
    }

    #[tokio::test]
    async fn import_rescheduling_earlier_uuid_into_later_uuid_slot_preserves_article_fk_and_merge_stats() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&dir.path().join("swap.db"))
            .await
            .unwrap();
        let repo = ProductRepo::new(pool.clone());

        let mut prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        let t1 = "2026-12-28T10:00:00Z".to_string();
        prod.created_at = t1.clone();
        prod.updated_at = t1.clone();
        repo.create(&prod).await.unwrap();

        // Guarantee lexicographical UUIDv7 order: id_a < id_b
        let id_a = "01940000-0000-7000-8000-000000000001".to_string();
        let id_b = "01940000-0000-7000-8000-000000000002".to_string();
        assert!(id_a < id_b);

        let make_sched = |id: String, keyword: &str, slot_index: i64, updated_at: &str| {
            ScheduledKeyword {
                id,
                product_id: prod.id.clone(),
                keyword: keyword.to_string(),
                search_volume: Some(500),
                demand_tier: DemandTier::Medium,
                difficulty: 25,
                opportunity_score: 80,
                volume_source: VolumeSource::AutocompleteSerp,
                article_type: ArticleType::Guide,
                article_subtype: ArticleSubtype::HowTo,
                target_length: TargetLength::Auto,
                quality_questions_json: "[]".into(),
                generation_source: KeywordGenerationSource::Chat,
                generation_context: String::new(),
                utc_scheduled_date: "2027-01-05".into(),
                slot_index,
                quality_answers_json: "{}".into(),
                status: ScheduledKeywordStatus::Scheduled,
                article_id: None,
                error_message: None,
                hold_for_human_review: false,
                content_collection: Default::default(),
                target_path_prefix: None,
                created_at: t1.clone(),
                updated_at: updated_at.to_string(),
            }
        };

        let sched_a = make_sched(id_a.clone(), "company enrichment api", 0, &t1);
        let sched_b = make_sched(id_b.clone(), "contact waterfall enrichment", 1, &t1);

        let article = Article {
            id: new_uuid_v7(),
            product_id: prod.id.clone(),
            scheduled_keyword_id: Some(id_b.clone()),
            keyword: "contact waterfall enrichment".into(),
            title: "Contact Waterfall Enrichment Guide".into(),
            slug: "contact-waterfall-enrichment".into(),
            meta_description: "Waterfall enrichment guide.".into(),
            content_markdown: "## Guide\n\nBody.".into(),
            content_html: "<h2>Guide</h2><p>Body.</p>".into(),
            image_url: None,
            image_local_path: None,
            image_alt: "Cover".into(),
            tags_json: "[]".into(),
            seo_score: 88,
            seo_breakdown_json: "{}".into(),
            fact_audit_json: "{}".into(),
            slop_lint_json: "{}".into(),
            word_count: 1550,
            status: ArticleStatus::Ready,
            published_at: None,
            publish_error: None,
            force_published: false,
            force_published_at: None,
            content_collection: Default::default(),
            target_path_prefix: None,
            created_at: t1.clone(),
            updated_at: t1.clone(),
        };

        let initial_bundle = WorkspaceBundle {
            schema_version: 1,
            exported_at: t1.clone(),
            product: prod.clone(),
            competitors: vec![],
            target_audiences: vec![],
            knowledge_sources: vec![],
            knowledge_facts: vec![],
            keywords_storage: vec![],
            scheduled_keywords: vec![sched_a, sched_b],
            link_targets: vec![],
            image_presets: vec![],
            articles: vec![article.clone()],
            integrations: vec![],
            ai_citation_questions: vec![],
        };
        import_workspace(&pool, &initial_bundle).await.unwrap();

        // Now reschedule: id_a (earlier UUIDv7) moves into id_b's slot (slot 1),
        // and id_b (later UUIDv7) moves to slot 0 (or slot 2), with newer updated_at t2,
        // while the article row referencing id_b keeps unchanged updated_at t1.
        let t2 = "2026-12-28T12:00:00Z".to_string();
        let mut swapped_bundle = export_workspace(&pool, &prod.id).await.unwrap();
        assert_eq!(swapped_bundle.scheduled_keywords[0].id, id_a);
        assert_eq!(swapped_bundle.scheduled_keywords[1].id, id_b);

        swapped_bundle.scheduled_keywords[0].slot_index = 1;
        swapped_bundle.scheduled_keywords[0].updated_at = t2.clone();
        swapped_bundle.scheduled_keywords[1].slot_index = 0;
        swapped_bundle.scheduled_keywords[1].updated_at = t2.clone();

        let stats = import_workspace(&pool, &swapped_bundle).await.unwrap();
        assert_eq!(stats.inserted, 0, "rescheduled rows must not count as inserted");
        assert_eq!(stats.updated, 2, "both rescheduled rows must count as updated");
        assert_eq!(stats.skipped_older, 2, "product and unchanged article skipped");

        let after = export_workspace(&pool, &prod.id).await.unwrap();
        assert_eq!(
            after.articles[0].scheduled_keyword_id.as_deref(),
            Some(id_b.as_str()),
            "articles.scheduled_keyword_id referencing id_b must remain intact"
        );
        assert_eq!(after.scheduled_keywords[0].id, id_a);
        assert_eq!(after.scheduled_keywords[0].slot_index, 1);
        assert_eq!(after.scheduled_keywords[1].id, id_b);
        assert_eq!(after.scheduled_keywords[1].slot_index, 0);
    }

    #[tokio::test]
    async fn import_rejects_mismatched_child_product_id_with_validation_error_and_zero_partial_writes() {
        let dir = tempfile::tempdir().unwrap();
        let pool = crate::db::init_pool(&dir.path().join("validation.db"))
            .await
            .unwrap();
        let repo = ProductRepo::new(pool.clone());

        let other_product = Product::new_default("Northstar", "https://northstar.example");
        repo.create(&other_product).await.unwrap();

        let incoming_product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        let ts = "2026-12-28T12:00:00Z".to_string();

        let valid_competitor = Competitor {
            id: new_uuid_v7(),
            product_id: incoming_product.id.clone(),
            name: "Apollo".into(),
            domain: "apollo.io".into(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };
        let mismatched_audience = TargetAudience {
            id: new_uuid_v7(),
            product_id: other_product.id.clone(), // belongs to Northstar, not AcmeAPI!
            persona_name: "Injected Persona".into(),
            description: "Should fail validation".into(),
            created_at: ts.clone(),
            updated_at: ts.clone(),
        };

        let malformed_bundle = WorkspaceBundle {
            schema_version: 1,
            exported_at: ts,
            product: incoming_product.clone(),
            competitors: vec![valid_competitor],
            target_audiences: vec![mismatched_audience],
            knowledge_sources: vec![],
            knowledge_facts: vec![],
            keywords_storage: vec![],
            scheduled_keywords: vec![],
            link_targets: vec![],
            image_presets: vec![],
            articles: vec![],
            integrations: vec![],
            ai_citation_questions: vec![],
        };

        let err = import_workspace(&pool, &malformed_bundle).await.unwrap_err();
        assert!(
            matches!(err, EngineError::Validation(_)),
            "expected EngineError::Validation, got {err:?}"
        );

        // Verify zero partial writes: incoming_product, valid_competitor, and mismatched_audience were NOT written.
        assert!(repo.get_optional(&incoming_product.id).await.unwrap().is_none());
        assert!(repo.list_competitors(&incoming_product.id).await.unwrap().is_empty());
        assert!(repo.list_target_audiences(&other_product.id).await.unwrap().is_empty());
    }
}
