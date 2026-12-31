use std::str::FromStr;

use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};

use crate::models::{Competitor, MachineSettings, Product, TargetAudience, VaultMode};
use crate::EngineError;

pub(crate) fn row_to_product(row: &SqliteRow) -> Result<Product, EngineError> {
    Ok(Product {
        id: row.try_get("id")?,
        name: row.try_get("name")?,
        website_url: row.try_get("website_url")?,
        blog_path_prefixes_json: row.try_get("blog_path_prefixes_json")?,
        language: row.try_get("language")?,
        country: row.try_get("country")?,
        description_md: row.try_get("description_md")?,
        brand_color: row.try_get("brand_color")?,
        design_md: row.try_get("design_md").unwrap_or_default(),
        design_tokens_json: row
            .try_get("design_tokens_json")
            .unwrap_or_else(|_| "{}".to_string()),
        tone_and_style: row.try_get("tone_and_style")?,
        style_sample_articles_json: row.try_get("style_sample_articles_json")?,
        global_article_instructions: row.try_get("global_article_instructions")?,
        global_keyword_instructions: row.try_get("global_keyword_instructions")?,
        auto_keywords_enabled: row.try_get::<i64, _>("auto_keywords_enabled")? != 0,
        auto_publish_enabled: row.try_get::<i64, _>("auto_publish_enabled")? != 0,
        publish_days_json: row.try_get("publish_days_json")?,
        publish_hour_utc: row.try_get("publish_hour_utc")?,
        internal_links_count: row.try_get("internal_links_count")?,
        only_prioritized_links: row.try_get::<i64, _>("only_prioritized_links")? != 0,
        image_provider: row.try_get("image_provider")?,
        image_style: row.try_get("image_style")?,
        featured_image_style: row.try_get("featured_image_style")?,
        custom_image_preset_id: row.try_get("custom_image_preset_id")?,
        custom_featured_preset_id: row.try_get("custom_featured_preset_id")?,
        toc_enabled: row.try_get::<i64, _>("toc_enabled")? != 0,
        video_enabled: row.try_get::<i64, _>("video_enabled")? != 0,
        youtube_channel_url: row.try_get("youtube_channel_url")?,
        cta_enabled: row.try_get::<i64, _>("cta_enabled")? != 0,
        infographics_enabled: row.try_get::<i64, _>("infographics_enabled")? != 0,
        emojis_enabled: row.try_get::<i64, _>("emojis_enabled")? != 0,
        mention_similar_products: row.try_get::<i64, _>("mention_similar_products")? != 0,
        first_person_enabled: row.try_get::<i64, _>("first_person_enabled")? != 0,
        asset_store_config_json: row.try_get("asset_store_config_json")?,
        logo_light_path: row.try_get("logo_light_path").unwrap_or(None),
        logo_dark_path: row.try_get("logo_dark_path").unwrap_or(None),
        logo_has_wordmark: row
            .try_get::<i64, _>("logo_has_wordmark")
            .map(|v| v != 0)
            .unwrap_or(false),
        scalable_hubs_config_json: row
            .try_get("scalable_hubs_config_json")
            .unwrap_or_else(|_| "{}".to_string()),
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_competitor(row: &SqliteRow) -> Result<Competitor, EngineError> {
    Ok(Competitor {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        name: row.try_get("name")?,
        domain: row.try_get("domain")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_target_audience(row: &SqliteRow) -> Result<TargetAudience, EngineError> {
    Ok(TargetAudience {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        persona_name: row.try_get("persona_name")?,
        description: row.try_get("description")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

fn row_to_machine_settings(row: &SqliteRow) -> Result<MachineSettings, EngineError> {
    let vault_mode_raw: String = row.try_get("vault_mode")?;
    Ok(MachineSettings {
        singleton_id: row.try_get("singleton_id")?,
        scheduler_enabled: row.try_get::<i64, _>("scheduler_enabled")? != 0,
        max_concurrent_clis: row.try_get("max_concurrent_clis")?,
        cli_paths_json: row.try_get("cli_paths_json")?,
        model_config_json: row
            .try_get("model_config_json")
            .unwrap_or_else(|_| "{}".to_string()),
        vault_mode: VaultMode::from_str(&vault_mode_raw)?,
    })
}

#[derive(Clone)]
pub struct ProductRepo {
    pool: SqlitePool,
}

impl ProductRepo {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn create(&self, product: &Product) -> Result<Product, EngineError> {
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
                first_person_enabled, asset_store_config_json,
                logo_light_path, logo_dark_path, logo_has_wordmark, scalable_hubs_config_json,
                created_at, updated_at
            ) VALUES (
                ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
            )",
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
        .bind(&product.logo_light_path)
        .bind(&product.logo_dark_path)
        .bind(i64::from(product.logo_has_wordmark))
        .bind(&product.scalable_hubs_config_json)
        .bind(&product.created_at)
        .bind(&product.updated_at)
        .execute(&self.pool)
        .await?;

        self.get(&product.id).await
    }

    pub async fn update(&self, product: &Product) -> Result<Product, EngineError> {
        let res = sqlx::query(
            "UPDATE products SET
                name = ?,
                website_url = ?,
                blog_path_prefixes_json = ?,
                language = ?,
                country = ?,
                description_md = ?,
                brand_color = ?,
                design_md = ?,
                design_tokens_json = ?,
                tone_and_style = ?,
                style_sample_articles_json = ?,
                global_article_instructions = ?,
                global_keyword_instructions = ?,
                auto_keywords_enabled = ?,
                auto_publish_enabled = ?,
                publish_days_json = ?,
                publish_hour_utc = ?,
                internal_links_count = ?,
                only_prioritized_links = ?,
                image_provider = ?,
                image_style = ?,
                featured_image_style = ?,
                custom_image_preset_id = ?,
                custom_featured_preset_id = ?,
                toc_enabled = ?,
                video_enabled = ?,
                youtube_channel_url = ?,
                cta_enabled = ?,
                infographics_enabled = ?,
                emojis_enabled = ?,
                mention_similar_products = ?,
                first_person_enabled = ?,
                asset_store_config_json = ?,
                logo_light_path = ?,
                logo_dark_path = ?,
                logo_has_wordmark = ?,
                scalable_hubs_config_json = ?,
                created_at = ?,
                updated_at = ?
            WHERE id = ?",
        )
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
        .bind(&product.logo_light_path)
        .bind(&product.logo_dark_path)
        .bind(i64::from(product.logo_has_wordmark))
        .bind(&product.scalable_hubs_config_json)
        .bind(&product.created_at)
        .bind(&product.updated_at)
        .bind(&product.id)
        .execute(&self.pool)
        .await?;

        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!(
                "product not found: {}",
                product.id
            )));
        }

        self.get(&product.id).await
    }

    pub async fn upsert(&self, product: &Product) -> Result<Product, EngineError> {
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
                first_person_enabled, asset_store_config_json,
                logo_light_path, logo_dark_path, logo_has_wordmark, scalable_hubs_config_json,
                created_at, updated_at
            ) VALUES (
                ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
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
                logo_light_path = excluded.logo_light_path,
                logo_dark_path = excluded.logo_dark_path,
                logo_has_wordmark = excluded.logo_has_wordmark,
                scalable_hubs_config_json = excluded.scalable_hubs_config_json,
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
        .bind(&product.logo_light_path)
        .bind(&product.logo_dark_path)
        .bind(i64::from(product.logo_has_wordmark))
        .bind(&product.scalable_hubs_config_json)
        .bind(&product.created_at)
        .bind(&product.updated_at)
        .execute(&self.pool)
        .await?;

        self.get(&product.id).await
    }

    pub async fn get(&self, id: &str) -> Result<Product, EngineError> {
        self.get_optional(id)
            .await?
            .ok_or_else(|| EngineError::NotFound(format!("product not found: {id}")))
    }

    pub async fn get_optional(&self, id: &str) -> Result<Option<Product>, EngineError> {
        let row = sqlx::query("SELECT * FROM products WHERE id = ?")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;

        row.as_ref().map(row_to_product).transpose()
    }

    pub async fn list(&self) -> Result<Vec<Product>, EngineError> {
        let rows = sqlx::query("SELECT * FROM products ORDER BY created_at ASC, id ASC")
            .fetch_all(&self.pool)
            .await?;

        rows.iter().map(row_to_product).collect()
    }

    pub async fn delete(&self, id: &str) -> Result<(), EngineError> {
        let res = sqlx::query("DELETE FROM products WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        if res.rows_affected() == 0 {
            return Err(EngineError::NotFound(format!("product not found: {id}")));
        }
        Ok(())
    }

    pub async fn get_machine_settings(&self) -> Result<MachineSettings, EngineError> {
        let row = sqlx::query("SELECT * FROM machine_settings WHERE singleton_id = 1")
            .fetch_optional(&self.pool)
            .await?;

        match row {
            Some(ref r) => row_to_machine_settings(r),
            None => {
                let defaults = MachineSettings::default();
                self.update_machine_settings(&defaults).await
            }
        }
    }

    pub async fn update_machine_settings(
        &self,
        settings: &MachineSettings,
    ) -> Result<MachineSettings, EngineError> {
        sqlx::query(
            "INSERT INTO machine_settings (
                singleton_id, scheduler_enabled, max_concurrent_clis, cli_paths_json, model_config_json, vault_mode
            ) VALUES (1, ?, ?, ?, ?, ?)
            ON CONFLICT(singleton_id) DO UPDATE SET
                scheduler_enabled = excluded.scheduler_enabled,
                max_concurrent_clis = excluded.max_concurrent_clis,
                cli_paths_json = excluded.cli_paths_json,
                model_config_json = excluded.model_config_json,
                vault_mode = excluded.vault_mode",
        )
        .bind(i64::from(settings.scheduler_enabled))
        .bind(settings.max_concurrent_clis)
        .bind(&settings.cli_paths_json)
        .bind(&settings.model_config_json)
        .bind(settings.vault_mode.as_str())
        .execute(&self.pool)
        .await?;

        let row = sqlx::query("SELECT * FROM machine_settings WHERE singleton_id = 1")
            .fetch_one(&self.pool)
            .await?;
        row_to_machine_settings(&row)
    }

    pub async fn set_scheduler_enabled(&self, enabled: bool) -> Result<MachineSettings, EngineError> {
        let mut current = self.get_machine_settings().await?;
        current.scheduler_enabled = enabled;
        self.update_machine_settings(&current).await
    }

    pub async fn upsert_competitor(&self, competitor: &Competitor) -> Result<Competitor, EngineError> {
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
        .bind(&competitor.id)
        .bind(&competitor.product_id)
        .bind(&competitor.name)
        .bind(&competitor.domain)
        .bind(&competitor.created_at)
        .bind(&competitor.updated_at)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query("SELECT * FROM competitors WHERE id = ?")
            .bind(&competitor.id)
            .fetch_one(&self.pool)
            .await?;
        row_to_competitor(&row)
    }

    pub async fn list_competitors(&self, product_id: &str) -> Result<Vec<Competitor>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM competitors WHERE product_id = ? ORDER BY created_at ASC, id ASC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_competitor).collect()
    }

    pub async fn delete_competitor(&self, id: &str) -> Result<(), EngineError> {
        sqlx::query("DELETE FROM competitors WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn upsert_target_audience(
        &self,
        audience: &TargetAudience,
    ) -> Result<TargetAudience, EngineError> {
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
        .bind(&audience.id)
        .bind(&audience.product_id)
        .bind(&audience.persona_name)
        .bind(&audience.description)
        .bind(&audience.created_at)
        .bind(&audience.updated_at)
        .execute(&self.pool)
        .await?;

        let row = sqlx::query("SELECT * FROM target_audiences WHERE id = ?")
            .bind(&audience.id)
            .fetch_one(&self.pool)
            .await?;
        row_to_target_audience(&row)
    }

    pub async fn list_target_audiences(
        &self,
        product_id: &str,
    ) -> Result<Vec<TargetAudience>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM target_audiences WHERE product_id = ? ORDER BY created_at ASC, id ASC",
        )
        .bind(product_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_target_audience).collect()
    }

    pub async fn delete_target_audience(&self, id: &str) -> Result<(), EngineError> {
        sqlx::query("DELETE FROM target_audiences WHERE id = ?")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::init_pool;
    use crate::models::{new_uuid_v7, now_utc_iso, VaultMode};
    use uuid::Uuid;

    #[tokio::test]
    async fn product_repo_crud_and_machine_settings_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("products.db")).await.unwrap();
        let repo = ProductRepo::new(pool);

        let mut acmeapi = Product::new_default("AcmeAPI", "https://acmeapi.example");
        let parsed_uuid = Uuid::parse_str(&acmeapi.id).unwrap();
        assert_eq!(parsed_uuid.get_version_num(), 7);
        assert_eq!(acmeapi.blog_path_prefixes(), vec!["/blog/".to_string()]);

        repo.create(&acmeapi).await.unwrap();
        let northstar = Product::new_default("Northstar", "https://northstar.example");
        repo.create(&northstar).await.unwrap();

        let all = repo.list().await.unwrap();
        assert_eq!(all.len(), 2);

        acmeapi.description_md = "B2B contact and company enrichment API.".to_string();
        acmeapi.auto_publish_enabled = true;
        acmeapi.updated_at = "2026-12-28T15:00:00Z".to_string();
        repo.update(&acmeapi).await.unwrap();

        let loaded = repo.get(&acmeapi.id).await.unwrap();
        assert_eq!(
            loaded.description_md,
            "B2B contact and company enrichment API."
        );
        assert!(loaded.auto_publish_enabled);

        let comp = Competitor {
            id: new_uuid_v7(),
            product_id: acmeapi.id.clone(),
            name: "Apollo".to_string(),
            domain: "apollo.io".to_string(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        repo.upsert_competitor(&comp).await.unwrap();
        assert_eq!(repo.list_competitors(&acmeapi.id).await.unwrap().len(), 1);

        let aud = TargetAudience {
            id: new_uuid_v7(),
            product_id: acmeapi.id.clone(),
            persona_name: "GTM Engineers".to_string(),
            description: "RevOps and growth engineers building enrichment pipelines".to_string(),
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };
        repo.upsert_target_audience(&aud).await.unwrap();
        assert_eq!(
            repo.list_target_audiences(&acmeapi.id).await.unwrap().len(),
            1
        );

        let initial_settings = repo.get_machine_settings().await.unwrap();
        assert!(!initial_settings.scheduler_enabled);
        assert_eq!(initial_settings.max_concurrent_clis, 2);

        let toggled = repo.set_scheduler_enabled(true).await.unwrap();
        assert!(toggled.scheduler_enabled);

        let mut custom_settings = toggled;
        custom_settings.max_concurrent_clis = 4;
        custom_settings.vault_mode = VaultMode::Keyring;
        custom_settings.cli_paths_json = r#"{"claude":"/opt/homebrew/bin/claude"}"#.to_string();
        repo.update_machine_settings(&custom_settings).await.unwrap();

        let reloaded_settings = repo.get_machine_settings().await.unwrap();
        assert!(reloaded_settings.scheduler_enabled);
        assert_eq!(reloaded_settings.max_concurrent_clis, 4);
        assert_eq!(reloaded_settings.vault_mode, VaultMode::Keyring);

        repo.delete(&acmeapi.id).await.unwrap();
        assert!(matches!(
            repo.get(&acmeapi.id).await,
            Err(EngineError::NotFound(_))
        ));
        assert!(repo.list_competitors(&acmeapi.id).await.unwrap().is_empty());
    }
}
