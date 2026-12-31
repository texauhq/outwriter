pub mod products;
pub mod sync;

use std::path::Path;
use std::time::Duration;

use crate::sqlx::sqlite::{
    SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous,
};
use crate::sqlx::{self, SqlitePool};

include!(concat!(env!("OUT_DIR"), "/embedded_migrations.rs"));

use crate::EngineError;

pub async fn init_pool(db_path: &Path) -> Result<SqlitePool, EngineError> {
    if let Some(parent) = db_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let options = SqliteConnectOptions::new()
        .filename(db_path)
        .create_if_missing(true)
        .journal_mode(SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_millis(5000))
        .synchronous(SqliteSynchronous::Normal);

    let pool = SqlitePoolOptions::new()
        .max_connections(8)
        .connect_with(options)
        .await?;

    embedded_migrator().run(&pool).await?;

    sqlx::query(
        "INSERT OR IGNORE INTO machine_settings (
            singleton_id, scheduler_enabled, max_concurrent_clis, cli_paths_json, vault_mode
        ) VALUES (1, 0, 2, '{}', 'file')",
    )
    .execute(&pool)
    .await?;

    Ok(pool)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::products::ProductRepo;
    use crate::models::{new_uuid_v7, now_utc_iso, Product};

    #[tokio::test]
    async fn pool_enables_wal_foreign_keys_busy_timeout_and_seeds_all_schema_tables() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("outwriter.db")).await.unwrap();

        let (journal_mode,): (String,) = sqlx::query_as("PRAGMA journal_mode;")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(journal_mode.to_lowercase(), "wal");

        let (foreign_keys,): (i64,) = sqlx::query_as("PRAGMA foreign_keys;")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(foreign_keys, 1);

        let (busy_timeout,): (i64,) = sqlx::query_as("PRAGMA busy_timeout;")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(busy_timeout, 5000);

        let expected_tables = [
            "machine_settings",
            "products",
            "competitors",
            "target_audiences",
            "knowledge_sources",
            "knowledge_facts",
            "knowledge_facts_fts",
            "keywords_storage",
            "scheduled_keywords",
            "keyword_chat_conversations",
            "keyword_chat_messages",
            "link_targets",
            "articles",
            "article_revisions",
            "image_presets",
            "gsc_connections",
            "gsc_page_metrics",
            "improvement_tasks",
            "integrations",
            "ai_citation_questions",
            "ai_citation_runs",
            "job_runs",
        ];

        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
                .fetch_all(&pool)
                .await
                .unwrap();
        let names: std::collections::HashSet<String> = rows.into_iter().map(|r| r.0).collect();

        for table in expected_tables {
            assert!(
                names.contains(table),
                "expected migration to create table {table}, found {names:?}"
            );
        }
    }

    #[tokio::test]
    async fn scheduled_keywords_enforces_unique_slot_per_product_and_date() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("slots.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        let now = now_utc_iso();
        sqlx::query(
            "INSERT INTO scheduled_keywords (
                id, product_id, keyword, utc_scheduled_date, slot_index, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(&prod.id)
        .bind("contact enrichment api")
        .bind("2027-01-05")
        .bind(0_i64)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let dup = sqlx::query(
            "INSERT INTO scheduled_keywords (
                id, product_id, keyword, utc_scheduled_date, slot_index, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(&prod.id)
        .bind("duplicate slot keyword")
        .bind("2027-01-05")
        .bind(0_i64)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await;
        assert!(dup.is_err(), "duplicate (product_id, date, slot_index) must fail");

        let out_of_range = sqlx::query(
            "INSERT INTO scheduled_keywords (
                id, product_id, keyword, utc_scheduled_date, slot_index, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(new_uuid_v7())
        .bind(&prod.id)
        .bind("fourth slot keyword")
        .bind("2027-01-05")
        .bind(3_i64)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await;
        assert!(out_of_range.is_err(), "slot_index 3 must fail CHECK constraint");
    }

    #[tokio::test]
    async fn knowledge_facts_fts_triggers_sync_insert_update_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("fts.db")).await.unwrap();
        let repo = ProductRepo::new(pool.clone());
        let prod = Product::new_default("AcmeAPI", "https://acmeapi.example");
        repo.create(&prod).await.unwrap();

        let fact_id = new_uuid_v7();
        let now = now_utc_iso();
        sqlx::query(
            "INSERT INTO knowledge_facts (
                id, product_id, source_id, category, claim_text, enabled, created_at, updated_at
            ) VALUES (?, ?, NULL, 'offer_prices', ?, 1, ?, ?)",
        )
        .bind(&fact_id)
        .bind(&prod.id)
        .bind("Company enrichment endpoint costs 1 credit per lookup")
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        let (initial_matches,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM knowledge_facts_fts fts
             JOIN knowledge_facts kf ON kf.rowid = fts.rowid
             WHERE knowledge_facts_fts MATCH 'enrichment' AND kf.id = ?",
        )
        .bind(&fact_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(initial_matches, 1);

        sqlx::query("UPDATE knowledge_facts SET claim_text = ? WHERE id = ?")
            .bind("Waterfall verification endpoint costs 2 credits per lookup")
            .bind(&fact_id)
            .execute(&pool)
            .await
            .unwrap();

        let (old_matches,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM knowledge_facts_fts WHERE knowledge_facts_fts MATCH 'enrichment'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(old_matches, 0);

        let (new_matches,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM knowledge_facts_fts WHERE knowledge_facts_fts MATCH 'waterfall'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(new_matches, 1);

        sqlx::query("DELETE FROM knowledge_facts WHERE id = ?")
            .bind(&fact_id)
            .execute(&pool)
            .await
            .unwrap();

        let (after_delete,): (i64,) = sqlx::query_as(
            "SELECT COUNT(*) FROM knowledge_facts_fts WHERE knowledge_facts_fts MATCH 'waterfall'",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(after_delete, 0);
    }

    #[test]
    fn embedded_migrator_matches_sqlx_core_directory_resolution() {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/migrations"));
        let resolved = sqlx_core::migrate::resolve_blocking(dir).unwrap();
        let embedded = embedded_migrator();
        assert_eq!(embedded.migrations.len(), resolved.len());
        for (emb, (res, _)) in embedded.migrations.iter().zip(resolved.iter()) {
            assert_eq!(emb.version, res.version);
            assert_eq!(emb.description, res.description);
            assert_eq!(emb.migration_type, res.migration_type);
            assert_eq!(emb.no_tx, res.no_tx);
            assert_eq!(emb.checksum.as_ref(), res.checksum.as_ref());
        }
    }

    #[tokio::test]
    async fn migration_0006_upgrades_failed_fact_drafts_to_human_review_and_preserves_fks() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("upgrade.db");
        let options = SqliteConnectOptions::new()
            .filename(&db_path)
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();

        // Run migrations 1..=5 first
        let mut pre = embedded_migrator();
        pre.migrations.to_mut().retain(|m| m.version < 6);
        pre.run(&pool).await.unwrap();

        let now = now_utc_iso();
        let prod_id = new_uuid_v7();
        let art_failed_id = new_uuid_v7();
        let art_clean_id = new_uuid_v7();

        sqlx::query(
            "INSERT INTO products (id, name, website_url, created_at, updated_at) VALUES (?, 'TestCo', 'https://test.co', ?, ?)",
        )
        .bind(&prod_id)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO articles (id, product_id, keyword, title, slug, fact_audit_json, status, created_at, updated_at)
             VALUES (?, ?, 'kw1', 'Blocked Draft', 'blocked-draft', '{\"passed\":false,\"violations\":[{\"quote\":\"x\",\"explanation\":\"y\",\"fix\":\"z\"}]}', 'draft', ?, ?)",
        )
        .bind(&art_failed_id)
        .bind(&prod_id)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        sqlx::query(
            "INSERT INTO articles (id, product_id, keyword, title, slug, fact_audit_json, status, created_at, updated_at)
             VALUES (?, ?, 'kw2', 'Clean Draft', 'clean-draft', '{\"passed\":true,\"violations\":[]}', 'draft', ?, ?)",
        )
        .bind(&art_clean_id)
        .bind(&prod_id)
        .bind(&now)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        // Foreign key child row referencing articles(id)
        sqlx::query(
            "INSERT INTO article_revisions (id, article_id, product_id, revision_number, reason, title, meta_description, content_markdown, created_at)
             VALUES (?, ?, ?, 1, 'initial', 'Blocked Draft', '', 'body', ?)",
        )
        .bind(new_uuid_v7())
        .bind(&art_failed_id)
        .bind(&prod_id)
        .bind(&now)
        .execute(&pool)
        .await
        .unwrap();

        // Now run full migrator including 0006
        embedded_migrator().run(&pool).await.unwrap();

        let (failed_status,): (String,) =
            sqlx::query_as("SELECT status FROM articles WHERE id = ?")
                .bind(&art_failed_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(failed_status, "human_review");

        let (clean_status,): (String,) =
            sqlx::query_as("SELECT status FROM articles WHERE id = ?")
                .bind(&art_clean_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(clean_status, "draft");

        let (rev_count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM article_revisions WHERE article_id = ?")
                .bind(&art_failed_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(rev_count, 1);
    }
}
