use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Duration as ChronoDuration, NaiveDate, Utc};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::{Deserialize, Serialize};
use crate::sqlx::sqlite::SqliteRow;
use crate::sqlx::{self, Row, SqlitePool};
use url::Url;

use crate::EngineError;
use crate::db::products::ProductRepo;
use crate::models::{GscAuthMode, GscConnection, GscPageMetric, new_uuid_v7, now_utc_iso};
use crate::secrets::Vault;

pub const DEFAULT_GSC_API_BASE_URL: &str = "https://searchconsole.googleapis.com/webmasters/v3";
pub const DEFAULT_GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
pub const GSC_READONLY_SCOPE: &str = "https://www.googleapis.com/auth/webmasters.readonly";

const MAX_TOP_QUERIES_PER_PAGE: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceAccountCredentials {
    pub client_email: String,
    pub private_key: String,
    #[serde(default)]
    pub token_uri: Option<String>,
}

impl ServiceAccountCredentials {
    pub fn normalized_private_key(&self) -> String {
        self.private_key
            .replace("\\r\\n", "\n")
            .replace("\\n", "\n")
            .replace("\r\n", "\n")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OauthCredentials {
    pub client_id: String,
    pub client_secret: String,
    pub refresh_token: String,
    #[serde(default)]
    pub token_uri: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GscQueryMetric {
    pub query: String,
    pub clicks: i64,
    pub impressions: i64,
    pub ctr: f64,
    pub avg_position: f64,
}

#[derive(Debug, Serialize)]
struct ServiceAccountJwtClaims {
    iss: String,
    scope: String,
    aud: String,
    iat: i64,
    exp: i64,
}

#[derive(Debug, Deserialize)]
struct GoogleTokenResponse {
    access_token: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SearchAnalyticsQueryRequest<'a> {
    start_date: String,
    end_date: String,
    dimensions: &'a [&'a str],
    row_limit: usize,
}

#[derive(Debug, Default, Deserialize)]
struct SearchAnalyticsQueryResponse {
    #[serde(default)]
    rows: Vec<SearchAnalyticsApiRow>,
}

#[derive(Debug, Deserialize)]
struct SearchAnalyticsApiRow {
    #[serde(default)]
    keys: Vec<String>,
    #[serde(default)]
    clicks: f64,
    #[serde(default)]
    impressions: f64,
    #[serde(default)]
    ctr: f64,
    #[serde(default)]
    position: f64,
}

#[derive(Debug, Default)]
struct PageAccumulator {
    has_direct_page_totals: bool,
    clicks: i64,
    impressions: i64,
    ctr: f64,
    avg_position: f64,
    weighted_position_sum: f64,
    queries: Vec<GscQueryMetric>,
}

pub(crate) fn row_to_gsc_connection(row: &SqliteRow) -> Result<GscConnection, EngineError> {
    let auth_mode_raw: String = row.try_get("auth_mode")?;
    Ok(GscConnection {
        id: row.try_get("id")?,
        product_id: row.try_get("product_id")?,
        property_url: row.try_get("property_url")?,
        auth_mode: GscAuthMode::from_str(&auth_mode_raw)?,
        account_email: row.try_get("account_email")?,
        secret_ref: row.try_get("secret_ref")?,
        last_synced_at: row.try_get("last_synced_at")?,
        last_error: row.try_get("last_error")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

pub(crate) fn row_to_gsc_page_metric(row: &SqliteRow) -> Result<GscPageMetric, EngineError> {
    Ok(GscPageMetric {
        product_id: row.try_get("product_id")?,
        page_url: row.try_get("page_url")?,
        clicks: row.try_get("clicks")?,
        impressions: row.try_get("impressions")?,
        ctr: row.try_get("ctr")?,
        avg_position: row.try_get("avg_position")?,
        top_queries_json: row.try_get("top_queries_json")?,
        synced_at: row.try_get("synced_at")?,
    })
}

pub fn encode_gsc_property_segment(property_url: &str) -> String {
    let mut encoded = String::with_capacity(property_url.len() + 16);
    for byte in property_url.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write;
            let _ = write!(&mut encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn is_loopback_url(raw_url: &str) -> bool {
    Url::parse(raw_url).ok().is_some_and(|u| {
        u.host_str().is_some_and(|h| {
            h.eq_ignore_ascii_case("localhost") || h == "127.0.0.1" || h == "::1" || h == "[::1]"
        })
    })
}

fn validate_and_extract_email(
    auth_mode: GscAuthMode,
    raw_json: &str,
) -> Result<Option<String>, EngineError> {
    match auth_mode {
        GscAuthMode::ServiceAccount => {
            let creds: ServiceAccountCredentials = serde_json::from_str(raw_json).map_err(|e| {
                EngineError::Validation(format!("invalid GSC service_account JSON: {e}"))
            })?;
            let email = creds.client_email.trim();
            if email.is_empty() {
                return Err(EngineError::Validation(
                    "GSC service_account JSON requires non-empty client_email".to_string(),
                ));
            }
            let pem = creds.normalized_private_key();
            if pem.trim().is_empty() {
                return Err(EngineError::Validation(
                    "GSC service_account JSON requires non-empty private_key".to_string(),
                ));
            }
            EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|e| {
                EngineError::Validation(format!(
                    "GSC service_account private_key is not a valid RSA PEM key: {e}"
                ))
            })?;
            Ok(Some(email.to_string()))
        }
        GscAuthMode::Oauth => {
            let creds: OauthCredentials = serde_json::from_str(raw_json).map_err(|e| {
                EngineError::Validation(format!("invalid GSC OAuth credentials JSON: {e}"))
            })?;
            if creds.client_id.trim().is_empty()
                || creds.client_secret.trim().is_empty()
                || creds.refresh_token.trim().is_empty()
            {
                return Err(EngineError::Validation(
                    "GSC OAuth credentials JSON requires client_id, client_secret, and refresh_token"
                        .to_string(),
                ));
            }
            Ok(None)
        }
        GscAuthMode::Composio => Ok(None),
    }
}

#[derive(Clone)]
pub struct GscClient {
    pool: SqlitePool,
    vault: Arc<Vault>,
    http_client: reqwest::Client,
    loopback_client: reqwest::Client,
    http_client_overridden: bool,
    api_base_url: String,
    token_url_override: Option<String>,
    composio_binary_override: Option<PathBuf>,
    request_timeout: Duration,
}

impl GscClient {
    pub fn new(pool: SqlitePool, vault: Arc<Vault>) -> Self {
        let http_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let loopback_client = reqwest::Client::builder()
            .user_agent("OutWriter/0.1")
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(30))
            .no_proxy()
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            pool,
            vault,
            http_client,
            loopback_client,
            http_client_overridden: false,
            api_base_url: DEFAULT_GSC_API_BASE_URL.to_string(),
            token_url_override: None,
            composio_binary_override: None,
            request_timeout: Duration::from_secs(30),
        }
    }

    pub fn with_composio_binary(mut self, path: impl Into<PathBuf>) -> Self {
        self.composio_binary_override = Some(path.into());
        self
    }

    pub fn with_http_client(mut self, client: reqwest::Client) -> Self {
        self.http_client = client;
        self.http_client_overridden = true;
        self
    }

    pub fn with_api_base_url(mut self, url: impl Into<String>) -> Self {
        self.api_base_url = url.into();
        self
    }

    pub fn with_token_url(mut self, url: impl Into<String>) -> Self {
        self.token_url_override = Some(url.into());
        self
    }

    pub fn with_request_timeout(mut self, timeout: Duration) -> Self {
        self.request_timeout = timeout;
        self
    }

    fn client_for(&self, url: &str) -> &reqwest::Client {
        if !self.http_client_overridden && is_loopback_url(url) {
            &self.loopback_client
        } else {
            &self.http_client
        }
    }

    pub async fn upsert_connection(
        &self,
        connection: &GscConnection,
        credentials_json: Option<&str>,
    ) -> Result<GscConnection, EngineError> {
        let product_id = connection.product_id.trim();
        if product_id.is_empty() {
            return Err(EngineError::Validation(
                "gsc_connection.product_id must not be empty".to_string(),
            ));
        }
        ProductRepo::new(self.pool.clone()).get(product_id).await?;

        let property_url = connection.property_url.trim();
        if property_url.is_empty() {
            return Err(EngineError::Validation(
                "gsc_connection.property_url must not be empty".to_string(),
            ));
        }
        if !property_url.starts_with("sc-domain:") {
            let parsed = Url::parse(property_url).map_err(|e| {
                EngineError::Validation(format!(
                    "gsc_connection.property_url must be sc-domain:<domain> or a valid HTTP(S) URL: {e}"
                ))
            })?;
            if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
                return Err(EngineError::Validation(format!(
                    "gsc_connection.property_url must use http://, https://, or sc-domain:: {property_url}"
                )));
            }
        }

        let existing = self.get_connection(product_id).await?;
        let effective_id = existing
            .as_ref()
            .map(|c| c.id.clone())
            .or_else(|| {
                let id = connection.id.trim();
                (!id.is_empty()).then(|| id.to_string())
            })
            .unwrap_or_else(new_uuid_v7);

        let effective_secret_ref = if connection.auth_mode == GscAuthMode::Composio {
            if !connection.secret_ref.trim().is_empty() {
                connection.secret_ref.trim().to_string()
            } else {
                "composio_cli".to_string()
            }
        } else if !connection.secret_ref.trim().is_empty() {
            connection.secret_ref.trim().to_string()
        } else if let Some(ref prev) = existing
            && !prev.secret_ref.trim().is_empty()
        {
            prev.secret_ref.clone()
        } else {
            format!("gsc_connection_{product_id}")
        };

        let mut inferred_email: Option<String> = None;
        if connection.auth_mode == GscAuthMode::Composio {
            if let Some(ref prev) = existing
                && prev.auth_mode != GscAuthMode::Composio
                && !prev.secret_ref.trim().is_empty()
                && prev.secret_ref != "composio_cli"
            {
                let _ = self.vault.delete_secret(&prev.secret_ref);
            }
        } else if let Some(raw_creds) = credentials_json.map(str::trim).filter(|s| !s.is_empty()) {
            inferred_email = validate_and_extract_email(connection.auth_mode, raw_creds)?;
            self.vault.set_secret(&effective_secret_ref, raw_creds)?;
            if let Some(ref prev) = existing
                && prev.secret_ref != effective_secret_ref
            {
                let _ = self.vault.delete_secret(&prev.secret_ref);
            }
        } else if self.vault.get_secret(&effective_secret_ref)?.is_none() {
            return Err(EngineError::Validation(format!(
                "missing GSC credentials in Vault for secret_ref '{effective_secret_ref}'"
            )));
        }

        let effective_email = connection
            .account_email
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .or(inferred_email)
            .or_else(|| existing.as_ref().and_then(|c| c.account_email.clone()));

        let now = now_utc_iso();
        let created_at = existing
            .as_ref()
            .map(|c| c.created_at.clone())
            .or_else(|| {
                let ts = connection.created_at.trim();
                (!ts.is_empty()).then(|| ts.to_string())
            })
            .unwrap_or_else(|| now.clone());

        sqlx::query(
            "INSERT INTO gsc_connections (
                id, product_id, property_url, auth_mode, account_email,
                secret_ref, last_synced_at, last_error, created_at, updated_at
            ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            ON CONFLICT(id) DO UPDATE SET
                product_id = excluded.product_id,
                property_url = excluded.property_url,
                auth_mode = excluded.auth_mode,
                account_email = excluded.account_email,
                secret_ref = excluded.secret_ref,
                last_error = excluded.last_error,
                updated_at = excluded.updated_at",
        )
        .bind(&effective_id)
        .bind(product_id)
        .bind(property_url)
        .bind(connection.auth_mode.as_str())
        .bind(&effective_email)
        .bind(&effective_secret_ref)
        .bind(&connection.last_synced_at)
        .bind(&connection.last_error)
        .bind(&created_at)
        .bind(&now)
        .execute(&self.pool)
        .await?;

        self.get_connection(product_id).await?.ok_or_else(|| {
            EngineError::NotFound(format!("gsc_connection not found for product {product_id}"))
        })
    }

    pub async fn get_connection(
        &self,
        product_id: &str,
    ) -> Result<Option<GscConnection>, EngineError> {
        let row = sqlx::query(
            "SELECT * FROM gsc_connections
             WHERE product_id = ?
             ORDER BY updated_at DESC, id ASC
             LIMIT 1",
        )
        .bind(product_id.trim())
        .fetch_optional(&self.pool)
        .await?;

        row.as_ref().map(row_to_gsc_connection).transpose()
    }

    pub async fn delete_connection(&self, product_id: &str) -> Result<(), EngineError> {
        let rows = sqlx::query("SELECT * FROM gsc_connections WHERE product_id = ?")
            .bind(product_id.trim())
            .fetch_all(&self.pool)
            .await?;

        if rows.is_empty() {
            return Err(EngineError::NotFound(format!(
                "no GSC connection configured for product {product_id}"
            )));
        }

        let connections: Vec<GscConnection> = rows
            .iter()
            .map(row_to_gsc_connection)
            .collect::<Result<Vec<_>, _>>()?;

        sqlx::query("DELETE FROM gsc_connections WHERE product_id = ?")
            .bind(product_id.trim())
            .execute(&self.pool)
            .await?;

        for conn in connections {
            if !conn.secret_ref.trim().is_empty() {
                let _ = self.vault.delete_secret(&conn.secret_ref);
            }
        }

        Ok(())
    }

    pub async fn list_page_metrics(
        &self,
        product_id: &str,
    ) -> Result<Vec<GscPageMetric>, EngineError> {
        let rows = sqlx::query(
            "SELECT * FROM gsc_page_metrics
             WHERE product_id = ?
             ORDER BY impressions DESC, clicks DESC, page_url ASC",
        )
        .bind(product_id.trim())
        .fetch_all(&self.pool)
        .await?;

        rows.iter().map(row_to_gsc_page_metric).collect()
    }

    pub async fn sync_28d_metrics(
        &self,
        product_id: &str,
    ) -> Result<Vec<GscPageMetric>, EngineError> {
        // GSC reporting data typically finalizes with a 2-day lag; query an inclusive 28-day window.
        let end_date = Utc::now().date_naive() - ChronoDuration::days(2);
        let start_date = end_date - ChronoDuration::days(27);
        self.sync_metrics_window(product_id, start_date, end_date)
            .await
    }

    pub async fn sync_metrics_window(
        &self,
        product_id: &str,
        start_date: NaiveDate,
        end_date: NaiveDate,
    ) -> Result<Vec<GscPageMetric>, EngineError> {
        if end_date < start_date {
            return Err(EngineError::Validation(format!(
                "GSC sync end_date ({end_date}) must be >= start_date ({start_date})"
            )));
        }

        let conn = self.get_connection(product_id).await?.ok_or_else(|| {
            EngineError::NotFound(format!(
                "no GSC connection configured for product {product_id}"
            ))
        })?;

        match self
            .perform_sync(&conn, start_date, end_date)
            .await
        {
            Ok(metrics) => Ok(metrics),
            Err(err) => {
                let now = now_utc_iso();
                let err_msg = err.to_string();
                let _ = sqlx::query(
                    "UPDATE gsc_connections SET last_error = ?, updated_at = ? WHERE id = ?",
                )
                .bind(&err_msg)
                .bind(&now)
                .bind(&conn.id)
                .execute(&self.pool)
                .await;
                Err(err)
            }
        }
    }

    async fn perform_sync(
        &self,
        conn: &GscConnection,
        start_date: NaiveDate,
        end_date: NaiveDate,
    ) -> Result<Vec<GscPageMetric>, EngineError> {
        let start_str = start_date.format("%Y-%m-%d").to_string();
        let end_str = end_date.format("%Y-%m-%d").to_string();

        let (page_rows, composio_pq_rows) = if conn.auth_mode == GscAuthMode::Composio {
            let (p_rows, pq_rows) = self
                .query_composio_search_analytics(&conn.property_url, &start_str, &end_str)
                .await?;
            (p_rows, Some(pq_rows))
        } else {
            let raw_secret = self
                .vault
                .get_secret(&conn.secret_ref)?
                .ok_or_else(|| {
                    EngineError::NotFound(format!(
                        "GSC credentials not found in Vault for key '{}'",
                        conn.secret_ref
                    ))
                })?;

            let access_token = match conn.auth_mode {
                GscAuthMode::ServiceAccount => {
                    let creds: ServiceAccountCredentials =
                        serde_json::from_str(&raw_secret).map_err(|e| {
                            EngineError::Validation(format!(
                                "failed to parse GSC service_account credentials JSON: {e}"
                            ))
                        })?;
                    self.exchange_service_account_token(&creds).await?
                }
                GscAuthMode::Oauth => {
                    let creds: OauthCredentials =
                        serde_json::from_str(&raw_secret).map_err(|e| {
                            EngineError::Validation(format!(
                                "failed to parse GSC OAuth credentials JSON: {e}"
                            ))
                        })?;
                    self.exchange_oauth_refresh_token(&creds).await?
                }
                GscAuthMode::Composio => String::new(),
            };

            let encoded_site = encode_gsc_property_segment(&conn.property_url);
            let endpoint = format!(
                "{}/sites/{encoded_site}/searchAnalytics/query",
                self.api_base_url.trim_end_matches('/')
            );

            let p_rows = self
                .query_search_analytics(
                    &endpoint,
                    &access_token,
                    &start_str,
                    &end_str,
                    &["page"],
                    5000,
                )
                .await?;
            let pq_rows = if !p_rows.is_empty() && p_rows.iter().all(|r| r.keys.len() <= 1) {
                Some(
                    self.query_search_analytics(
                        &endpoint,
                        &access_token,
                        &start_str,
                        &end_str,
                        &["page", "query"],
                        25_000,
                    )
                    .await?,
                )
            } else {
                None
            };
            (p_rows, pq_rows)
        };

        let mut pages: HashMap<String, PageAccumulator> = HashMap::new();
        let mut saw_two_key_rows_in_first_call = false;

        for row in page_rows {
            if row.keys.is_empty() {
                continue;
            }
            let page_url = row.keys[0].trim().to_string();
            if page_url.is_empty() {
                continue;
            }
            let clicks = row.clicks.round().max(0.0) as i64;
            let impressions = row.impressions.round().max(0.0) as i64;

            if row.keys.len() == 1 {
                let acc = pages.entry(page_url).or_default();
                acc.has_direct_page_totals = true;
                acc.clicks = clicks;
                acc.impressions = impressions;
                acc.ctr = if row.ctr > 0.0 {
                    row.ctr
                } else if impressions > 0 {
                    clicks as f64 / impressions as f64
                } else {
                    0.0
                };
                acc.avg_position = row.position;
            } else {
                saw_two_key_rows_in_first_call = true;
                let query_str = row.keys[1].trim().to_string();
                let acc = pages.entry(page_url).or_default();
                acc.clicks = acc.clicks.saturating_add(clicks);
                acc.impressions = acc.impressions.saturating_add(impressions);
                acc.weighted_position_sum += row.position * (impressions.max(1) as f64);
                if !query_str.is_empty() {
                    acc.queries.push(GscQueryMetric {
                        query: query_str,
                        clicks,
                        impressions,
                        ctr: if row.ctr > 0.0 {
                            row.ctr
                        } else if impressions > 0 {
                            clicks as f64 / impressions as f64
                        } else {
                            0.0
                        },
                        avg_position: row.position,
                    });
                }
            }
        }

        if !saw_two_key_rows_in_first_call
            && !pages.is_empty()
            && let Some(page_query_rows) = composio_pq_rows
        {

            for row in page_query_rows {
                if row.keys.len() < 2 {
                    continue;
                }
                let page_url = row.keys[0].trim().to_string();
                let query_str = row.keys[1].trim().to_string();
                if page_url.is_empty() || query_str.is_empty() {
                    continue;
                }
                let clicks = row.clicks.round().max(0.0) as i64;
                let impressions = row.impressions.round().max(0.0) as i64;

                let acc = pages.entry(page_url).or_default();
                if !acc.has_direct_page_totals {
                    acc.clicks = acc.clicks.saturating_add(clicks);
                    acc.impressions = acc.impressions.saturating_add(impressions);
                    acc.weighted_position_sum += row.position * (impressions.max(1) as f64);
                }
                acc.queries.push(GscQueryMetric {
                    query: query_str,
                    clicks,
                    impressions,
                    ctr: if row.ctr > 0.0 {
                        row.ctr
                    } else if impressions > 0 {
                        clicks as f64 / impressions as f64
                    } else {
                        0.0
                    },
                    avg_position: row.position,
                });
            }
        }

        let synced_at = now_utc_iso();
        let mut metrics_to_store = Vec::with_capacity(pages.len());

        for (page_url, mut acc) in pages {
            acc.queries.sort_by(|a, b| {
                b.impressions
                    .cmp(&a.impressions)
                    .then_with(|| b.clicks.cmp(&a.clicks))
                    .then_with(|| a.query.cmp(&b.query))
            });
            acc.queries.truncate(MAX_TOP_QUERIES_PER_PAGE);

            let (ctr, avg_position) = if acc.has_direct_page_totals {
                (acc.ctr, acc.avg_position)
            } else {
                let computed_ctr = if acc.impressions > 0 {
                    acc.clicks as f64 / acc.impressions as f64
                } else {
                    0.0
                };
                let denom = acc.impressions.max(acc.queries.len() as i64).max(1) as f64;
                (computed_ctr, acc.weighted_position_sum / denom)
            };

            let top_queries_json = serde_json::to_string(&acc.queries)?;
            metrics_to_store.push(GscPageMetric {
                product_id: conn.product_id.clone(),
                page_url,
                clicks: acc.clicks,
                impressions: acc.impressions,
                ctr,
                avg_position,
                top_queries_json,
                synced_at: synced_at.clone(),
            });
        }

        metrics_to_store.sort_by(|a, b| {
            b.impressions
                .cmp(&a.impressions)
                .then_with(|| b.clicks.cmp(&a.clicks))
                .then_with(|| a.page_url.cmp(&b.page_url))
        });

        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM gsc_page_metrics WHERE product_id = ?")
            .bind(&conn.product_id)
            .execute(&mut *tx)
            .await?;

        for metric in &metrics_to_store {
            sqlx::query(
                "INSERT INTO gsc_page_metrics (
                    product_id, page_url, clicks, impressions, ctr,
                    avg_position, top_queries_json, synced_at
                ) VALUES (?, ?, ?, ?, ?, ?, ?, ?)
                ON CONFLICT(product_id, page_url) DO UPDATE SET
                    clicks = excluded.clicks,
                    impressions = excluded.impressions,
                    ctr = excluded.ctr,
                    avg_position = excluded.avg_position,
                    top_queries_json = excluded.top_queries_json,
                    synced_at = excluded.synced_at",
            )
            .bind(&metric.product_id)
            .bind(&metric.page_url)
            .bind(metric.clicks)
            .bind(metric.impressions)
            .bind(metric.ctr)
            .bind(metric.avg_position)
            .bind(&metric.top_queries_json)
            .bind(&metric.synced_at)
            .execute(&mut *tx)
            .await?;
        }

        sqlx::query(
            "UPDATE gsc_connections
             SET last_synced_at = ?, last_error = NULL, updated_at = ?
             WHERE id = ?",
        )
        .bind(&synced_at)
        .bind(&synced_at)
        .bind(&conn.id)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;

        self.list_page_metrics(&conn.product_id).await
    }

    fn effective_token_url(&self, creds_token_uri: Option<&str>) -> String {
        self.token_url_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| creds_token_uri.map(str::trim).filter(|s| !s.is_empty()))
            .unwrap_or(DEFAULT_GOOGLE_TOKEN_URL)
            .to_string()
    }

    async fn exchange_service_account_token(
        &self,
        creds: &ServiceAccountCredentials,
    ) -> Result<String, EngineError> {
        let token_url = self.effective_token_url(creds.token_uri.as_deref());
        let now_unix = Utc::now().timestamp();
        let claims = ServiceAccountJwtClaims {
            iss: creds.client_email.trim().to_string(),
            scope: GSC_READONLY_SCOPE.to_string(),
            aud: token_url.clone(),
            iat: now_unix,
            exp: now_unix + 3600,
        };

        let pem = creds.normalized_private_key();
        let encoding_key = EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|e| {
            EngineError::Validation(format!("invalid GSC service account RSA PEM: {e}"))
        })?;

        let assertion = encode(&Header::new(Algorithm::RS256), &claims, &encoding_key).map_err(
            |e| EngineError::External(format!("failed to sign GSC RS256 JWT assertion: {e}")),
        )?;

        let form_body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer")
            .append_pair("assertion", &assertion)
            .finish();

        self.post_token_form(&token_url, form_body).await
    }

    async fn exchange_oauth_refresh_token(
        &self,
        creds: &OauthCredentials,
    ) -> Result<String, EngineError> {
        let token_url = self.effective_token_url(creds.token_uri.as_deref());
        let form_body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("grant_type", "refresh_token")
            .append_pair("client_id", creds.client_id.trim())
            .append_pair("client_secret", creds.client_secret.trim())
            .append_pair("refresh_token", creds.refresh_token.trim())
            .finish();

        self.post_token_form(&token_url, form_body).await
    }

    async fn post_token_form(
        &self,
        token_url: &str,
        form_body: String,
    ) -> Result<String, EngineError> {
        let resp = self
            .client_for(token_url)
            .post(token_url)
            .timeout(self.request_timeout)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(form_body)
            .send()
            .await
            .map_err(|e| {
                EngineError::External(format!("GSC OAuth2 token exchange failed: {e}"))
            })?;

        let status = resp.status();
        let body_text = resp.text().await.map_err(|e| {
            EngineError::External(format!("failed reading GSC OAuth2 token response: {e}"))
        })?;

        if !status.is_success() {
            return Err(EngineError::External(format!(
                "GSC OAuth2 token endpoint returned HTTP {status}: {body_text}"
            )));
        }

        let parsed: GoogleTokenResponse = serde_json::from_str(&body_text).map_err(|e| {
            EngineError::External(format!("invalid GSC OAuth2 token JSON response: {e}"))
        })?;
        let token = parsed.access_token.trim().to_string();
        if token.is_empty() {
            return Err(EngineError::External(
                "GSC OAuth2 token response contained empty access_token".to_string(),
            ));
        }

        Ok(token)
    }

    async fn query_search_analytics(
        &self,
        endpoint: &str,
        access_token: &str,
        start_date: &str,
        end_date: &str,
        dimensions: &[&str],
        row_limit: usize,
    ) -> Result<Vec<SearchAnalyticsApiRow>, EngineError> {
        let req_body = SearchAnalyticsQueryRequest {
            start_date: start_date.to_string(),
            end_date: end_date.to_string(),
            dimensions,
            row_limit,
        };

        let resp = self
            .client_for(endpoint)
            .post(endpoint)
            .timeout(self.request_timeout)
            .header("Authorization", format!("Bearer {access_token}"))
            .json(&req_body)
            .send()
            .await
            .map_err(|e| {
                EngineError::External(format!("GSC searchAnalytics/query request failed: {e}"))
            })?;

        let status = resp.status();
        let body_text = resp.text().await.map_err(|e| {
            EngineError::External(format!("failed reading GSC searchAnalytics body: {e}"))
        })?;

        if !status.is_success() {
            return Err(EngineError::External(format!(
                "GSC searchAnalytics/query returned HTTP {status}: {body_text}"
            )));
        }

        let parsed: SearchAnalyticsQueryResponse =
            serde_json::from_str(&body_text).map_err(|e| {
                EngineError::External(format!("invalid GSC searchAnalytics JSON: {e}"))
            })?;

        Ok(parsed.rows)
    }

    fn resolve_composio_binary(&self) -> Result<PathBuf, EngineError> {
        if let Some(ref custom) = self.composio_binary_override {
            return Ok(custom.clone());
        }
        let existing = std::env::var_os("PATH");
        let home = std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from);
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
        let localappdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        let dirs = crate::providers::cli::build_augmented_path_dirs(
            existing.as_deref(),
            cfg!(windows),
            home.as_deref(),
            appdata.as_deref(),
            localappdata.as_deref(),
        );
        let search_path = std::env::join_paths(dirs).unwrap_or_default();
        let binary_name = if cfg!(windows) {
            "composio.cmd"
        } else {
            "composio"
        };
        which::which_in(binary_name, Some(&search_path), std::env::temp_dir())
            .or_else(|_| which::which_in("composio", Some(&search_path), std::env::temp_dir()))
            .map_err(|e| {
                EngineError::NotFound(format!(
                    "composio CLI not found in PATH (`composio link google_search_console`): {e}"
                ))
            })
    }

    async fn query_composio_search_analytics(
        &self,
        property_url: &str,
        start_date: &str,
        end_date: &str,
    ) -> Result<(Vec<SearchAnalyticsApiRow>, Vec<SearchAnalyticsApiRow>), EngineError> {
        let bin = self.resolve_composio_binary()?;
        let page_arg = serde_json::json!({
            "site_url": property_url,
            "start_date": start_date,
            "end_date": end_date,
            "dimensions": ["page"],
            "search_type": "web",
            "row_limit": 2500,
            "start_row": 0
        })
        .to_string();
        let pq_arg = serde_json::json!({
            "site_url": property_url,
            "start_date": start_date,
            "end_date": end_date,
            "dimensions": ["page", "query"],
            "search_type": "web",
            "row_limit": 5000,
            "start_row": 0
        })
        .to_string();

        let mut cmd = tokio::process::Command::new(&bin);
        cmd.args([
            "execute",
            "--parallel",
            "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
            "-d",
            &page_arg,
            "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
            "-d",
            &pq_arg,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

        let output = tokio::time::timeout(Duration::from_secs(90), cmd.output())
            .await
            .map_err(|_| {
                EngineError::External("composio GSC query timed out after 90s".to_string())
            })?
            .map_err(|e| {
                EngineError::External(format!("failed spawning composio CLI: {e}"))
            })?;

        let stdout_str = String::from_utf8_lossy(&output.stdout);
        let stderr_str = String::from_utf8_lossy(&output.stderr);
        if !output.status.success() {
            let detail = if !stderr_str.trim().is_empty() {
                stderr_str.trim()
            } else {
                stdout_str.trim()
            };
            return Err(EngineError::External(format!(
                "composio GSC query failed: {detail}"
            )));
        }

        let root_json = extract_trailing_json_object(&stdout_str).ok_or_else(|| {
            EngineError::External(
                "composio CLI output did not contain a JSON result envelope".to_string(),
            )
        })?;

        let results = root_json
            .get("results")
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                EngineError::External(
                    "composio parallel output missing `results` array".to_string(),
                )
            })?;

        if results.len() < 2 {
            return Err(EngineError::External(format!(
                "composio parallel output returned {} result(s), expected 2",
                results.len()
            )));
        }

        let page_rows = extract_composio_rows_entry(&results[0]).await?;
        let pq_rows = extract_composio_rows_entry(&results[1]).await?;
        Ok((page_rows, pq_rows))
    }
}

fn extract_trailing_json_object(raw: &str) -> Option<serde_json::Value> {
    for (idx, ch) in raw.char_indices() {
        if ch == '{'
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw[idx..].trim())
        {
            return Some(val);
        }
    }
    None
}

async fn extract_composio_rows_entry(
    entry: &serde_json::Value,
) -> Result<Vec<SearchAnalyticsApiRow>, EngineError> {
    if entry.get("successful").and_then(|v| v.as_bool()) == Some(false) {
        let err_msg = entry
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("unknown composio tool error");
        return Err(EngineError::External(format!(
            "composio GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY failed: {err_msg}"
        )));
    }

    let payload_val = if let Some(file_path) = entry
        .get("outputFilePath")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
    {
        let raw = tokio::fs::read_to_string(file_path).await.map_err(|e| {
            EngineError::External(format!(
                "failed reading composio outputFilePath '{file_path}': {e}"
            ))
        })?;
        serde_json::from_str::<serde_json::Value>(&raw).map_err(|e| {
            EngineError::External(format!(
                "invalid JSON in composio outputFilePath '{file_path}': {e}"
            ))
        })?
    } else {
        entry.clone()
    };

    let rows_val = payload_val
        .get("data")
        .and_then(|d| d.get("rows"))
        .or_else(|| payload_val.get("rows"))
        .cloned()
        .unwrap_or_else(|| serde_json::Value::Array(Vec::new()));

    serde_json::from_value::<Vec<SearchAnalyticsApiRow>>(rows_val).map_err(|e| {
        EngineError::External(format!(
            "failed deserializing composio GSC rows: {e}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
    use serde::Deserialize;
    use serde_json::json;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::*;
    use crate::db::init_pool;
    use crate::db::products::ProductRepo;
    use crate::models::{GscAuthMode, Product, new_uuid_v7, now_utc_iso};

    const TEST_SA_PRIVATE_KEY_PEM: &str = "-----BEGIN PRIVATE KEY-----\n\
MIIEvAIBADANBgkqhkiG9w0BAQEFAASCBKYwggSiAgEAAoIBAQC1c+LRPmsMA2ll\n\
ijB1ZerD+4JFLvCXJF5+E8zPmGLOITAHTtYoQfguqStEUoy5tIZAPjn/u7Wvb0ej\n\
4vth5EnawIfdlevuY+C9uYmFr/NfmH+YyO3vCcs5qK3bghkTGnuEYfm/EcXc37vZ\n\
QiQPFGJ6Jr+4NfDWihskLR4eD2pVa3Hp2BTggmf8TLQiug/GPxsTm2i62FYcRZ/5\n\
xaKosmk9sFERE8ASjQoVTAj0lV6zqed7wwkulCYtPSz+9i6U+0Cdgn96avPUeiVU\n\
cLBN4QCqfS38jG7k8SjCs95pgBtCQvwcJEf823Vchua14Yqt0ndIxHWLvVCNMTnZ\n\
nXSykDxBAgMBAAECggEAAZxnfyTEENiFCI9XvTuWIDa+9B35yag7aOh0aBOL7UVB\n\
+L8jV2q4RTMIGuZ2GJIa0uZAh+HM5+uLp++8fEzJZ3JgFGxzyn9PUgTkJMRMW4Dy\n\
QU8nnmCkidjKoBs/XW4lyoXfiJnT8zlG6NOpl/sOAaRPXX94WaHC0l0ujj0UHEF0\n\
0POgaN5t2+EfyBT8IBUlAwtsbvLfK4YFY1AecccqhW6TSwgCeH+Qh5Ubv7AiK/7c\n\
es+UsRi3Z6WUwxGL0Yl9+/EkYLJviSKteHrLJiPzHiLHzvFbhHXyz4W7J3lRhpGC\n\
h+/gjZfr1W0HtRvV8OmSkVYWPzMra1X+IyyFwZTPAQKBgQDw4tKp6/JpHoKVwXS/\n\
F82Q/ZWcEb+SkiIEIS7rDiFY9Z/5vOuDrxgX1BO0TU9k+ciiPA+bKopk6uKBA1qF\n\
HmyouVRfXKNGcum3WpVbKVp3MCLThN/Xa0Yd+icgM+N/l1UVUz2znW7xOJz2biSq\n\
T01eUZE844HoMyC5XNf+Oo5EwQKBgQDA1m2ve/uDCoKQkwJDr6GGQ1BmTCdv66z9\n\
jbTdyjp5yt/Um4jaHjoSpwPMu+Ts11SR75yMsfQOyJF2R9YskXckKgbMjK6lsP8w\n\
dfPcIsNxeaC0wfxF8FclzM63qDKPJojTw+Uj5uFngzc/be2qNhAucOkTUzqSTH3E\n\
L1HDzgJXgQKBgDDBqGQuVr2CKGpJYuj+12Pef/a7/Ouc2ne9g7KeBI/t/3hcDct0\n\
mErSaT6YW1aT3FFCGOKORL7ScBAu7pZ9Jv8rq/E1XfL3dWjgU9TE1QPE4XewsGH4\n\
25Nbu6mf9w8vQVB0rct6NSdsDxEuEAvMy1so5V3Oqs+l8ZyzNyDFF2DBAoGAJnae\n\
yjHgqPKfuFaaTQXrIeyrTLxD4X8QskJhoRuFLmXY339mfJsq2i2WBHA16UfKBpHU\n\
l/umwowe94i8n4ckTIJVeNdWvpXfULs2OOJ2OVwZQfSvbQPTXibL1LYn34XAJP0d\n\
51tV+l+h1XUHwrul3p2G3+Pp+uRm8Yq+tF+S+AECgYANiYuzuKtW+n5vQEUc3KmM\n\
PRgODHNH6sf3evUbmlY+33JGvWiDioO9UAkr2/ZwaebBQMM9y0iN8a0I1x3Utrp6\n\
JREyhcmrRqkfyvD5nasYw+xHg9CEiVOTgWrqS0UO//0g6ZAVNeltMgUhOPyOErge\n\
WNuQvlwZPnhS4dIC6B5sfw==\n\
-----END PRIVATE KEY-----";

    const TEST_SA_PUBLIC_KEY_PEM: &str = "-----BEGIN PUBLIC KEY-----\n\
MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAtXPi0T5rDANpZYowdWXq\n\
w/uCRS7wlyRefhPMz5hiziEwB07WKEH4LqkrRFKMubSGQD45/7u1r29Ho+L7YeRJ\n\
2sCH3ZXr7mPgvbmJha/zX5h/mMjt7wnLOait24IZExp7hGH5vxHF3N+72UIkDxRi\n\
eia/uDXw1oobJC0eHg9qVWtx6dgU4IJn/Ey0IroPxj8bE5touthWHEWf+cWiqLJp\n\
PbBRERPAEo0KFUwI9JVes6nne8MJLpQmLT0s/vYulPtAnYJ/emrz1HolVHCwTeEA\n\
qn0t/Ixu5PEowrPeaYAbQkL8HCRH/Nt1XIbmteGKrdJ3SMR1i71QjTE52Z10spA8\n\
QQIDAQAB\n\
-----END PUBLIC KEY-----";

    #[derive(Debug, Deserialize)]
    struct VerifiedSaClaims {
        iss: String,
        scope: String,
        aud: String,
        iat: i64,
        exp: i64,
    }

    #[tokio::test]
    async fn gsc_service_account_rs256_jwt_and_oauth_refresh_sync_28d_metrics_and_persist_top_queries()
    {
        let dir = tempfile::tempdir().unwrap();
        let pool = init_pool(&dir.path().join("gsc.db")).await.unwrap();
        let vault = Arc::new(Vault::new_file(
            dir.path().join("secrets.vault"),
            b"gsc-test-master-key",
        ));

        let product = Product::new_default("AcmeAPI", "https://acmeapi.example");
        ProductRepo::new(pool.clone()).create(&product).await.unwrap();

        let server = MockServer::start().await;
        let token_url = format!("{}/oauth2/token", server.uri());
        let api_base_url = format!("{}/webmasters/v3", server.uri());

        Mock::given(method("POST"))
            .and(path("/oauth2/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "ya29.sa_mock_access_token",
                "token_type": "Bearer",
                "expires_in": 3600
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path(
                "/webmasters/v3/sites/https%3A%2F%2Facmeapi.example%2F/searchAnalytics/query",
            ))
            .and(header("authorization", "Bearer ya29.sa_mock_access_token"))
            .respond_with(|req: &wiremock::Request| {
                let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
                let dims: Vec<&str> = body["dimensions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect();

                if dims == ["page"] {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "rows": [
                            {
                                "keys": ["https://acmeapi.example/blog/sales-ops-tools"],
                                "clicks": 42.0,
                                "impressions": 2800.0,
                                "ctr": 0.015,
                                "position": 11.4
                            },
                            {
                                "keys": ["https://acmeapi.example/pricing"],
                                "clicks": 95,
                                "impressions": 1900,
                                "ctr": 0.05,
                                "position": 4.2
                            }
                        ]
                    }))
                } else {
                    ResponseTemplate::new(200).set_body_json(json!({
                        "rows": [
                            {
                                "keys": ["https://acmeapi.example/blog/sales-ops-tools", "sales ops tools"],
                                "clicks": 30,
                                "impressions": 2100,
                                "ctr": 0.01428,
                                "position": 10.9
                            },
                            {
                                "keys": ["https://acmeapi.example/blog/sales-ops-tools", "best revops software"],
                                "clicks": 12,
                                "impressions": 700,
                                "ctr": 0.01714,
                                "position": 12.9
                            }
                        ]
                    }))
                }
            })
            .mount(&server)
            .await;

        let client = GscClient::new(pool.clone(), vault.clone())
            .with_api_base_url(&api_base_url)
            .with_token_url(&token_url);

        let sa_creds_json = json!({
            "type": "service_account",
            "client_email": "gsc-bot@acmeapi-seo.iam.gserviceaccount.com",
            "private_key": TEST_SA_PRIVATE_KEY_PEM,
            "token_uri": token_url
        })
        .to_string();

        let conn_input = GscConnection {
            id: new_uuid_v7(),
            product_id: product.id.clone(),
            property_url: "https://acmeapi.example/".to_string(),
            auth_mode: GscAuthMode::ServiceAccount,
            account_email: None,
            secret_ref: String::new(),
            last_synced_at: None,
            last_error: None,
            created_at: now_utc_iso(),
            updated_at: now_utc_iso(),
        };

        let saved_conn = client
            .upsert_connection(&conn_input, Some(&sa_creds_json))
            .await
            .unwrap();
        assert_eq!(
            saved_conn.account_email.as_deref(),
            Some("gsc-bot@acmeapi-seo.iam.gserviceaccount.com")
        );
        assert!(!saved_conn.secret_ref.is_empty());

        let synced = client.sync_28d_metrics(&product.id).await.unwrap();
        assert_eq!(synced.len(), 2);

        // Cryptographically verify RS256 JWT assertion sent to /oauth2/token
        let received = server.received_requests().await.unwrap();
        let token_req = received
            .iter()
            .find(|r| r.url.path() == "/oauth2/token")
            .expect("expected /oauth2/token call");
        let form: HashMap<String, String> =
            url::form_urlencoded::parse(&token_req.body).into_owned().collect();
        assert_eq!(
            form.get("grant_type").map(String::as_str),
            Some("urn:ietf:params:oauth:grant-type:jwt-bearer")
        );
        let assertion = form.get("assertion").expect("expected JWT assertion");
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[&token_url]);
        let decoded = decode::<VerifiedSaClaims>(
            assertion,
            &DecodingKey::from_rsa_pem(TEST_SA_PUBLIC_KEY_PEM.as_bytes()).unwrap(),
            &validation,
        )
        .expect("RS256 signature and claims should verify");
        assert_eq!(
            decoded.claims.iss,
            "gsc-bot@acmeapi-seo.iam.gserviceaccount.com"
        );
        assert_eq!(decoded.claims.aud, token_url);
        assert_eq!(decoded.claims.scope, GSC_READONLY_SCOPE);
        assert_eq!(decoded.claims.exp - decoded.claims.iat, 3600);

        // Verify persisted metrics + top_queries_json + last_synced_at
        let stored = client.list_page_metrics(&product.id).await.unwrap();
        assert_eq!(stored.len(), 2);
        let blog_row = stored
            .iter()
            .find(|m| m.page_url == "https://acmeapi.example/blog/sales-ops-tools")
            .unwrap();
        assert_eq!(blog_row.clicks, 42);
        assert_eq!(blog_row.impressions, 2800);
        assert!((blog_row.avg_position - 11.4).abs() < 1e-6);
        let top_queries: Vec<GscQueryMetric> =
            serde_json::from_str(&blog_row.top_queries_json).unwrap();
        assert_eq!(top_queries.len(), 2);
        assert_eq!(top_queries[0].query, "sales ops tools");
        assert_eq!(top_queries[0].impressions, 2100);

        let updated_conn = client.get_connection(&product.id).await.unwrap().unwrap();
        assert!(updated_conn.last_synced_at.is_some());
        assert!(updated_conn.last_error.is_none());

        // Now verify OAuth refresh_token flow and error recording on another product
        let northstar = Product::new_default("Northstar", "https://northstar.example");
        ProductRepo::new(pool.clone()).create(&northstar).await.unwrap();

        let oauth_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "access_token": "ya29.oauth_refreshed_token"
            })))
            .mount(&oauth_server)
            .await;
        Mock::given(method("POST"))
            .and(path(
                "/gsc/sites/sc-domain%3Anorthstar.example/searchAnalytics/query",
            ))
            .and(header("authorization", "Bearer ya29.oauth_refreshed_token"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "rows": [
                    {
                        "keys": ["https://northstar.example/blog/linkedin-automation", "linkedin automation"],
                        "clicks": 15,
                        "impressions": 900,
                        "ctr": 0.0166,
                        "position": 8.4
                    }
                ]
            })))
            .mount(&oauth_server)
            .await;

        let oauth_client = GscClient::new(pool.clone(), vault.clone())
            .with_api_base_url(format!("{}/gsc", oauth_server.uri()))
            .with_token_url(format!("{}/token", oauth_server.uri()));

        let oauth_creds = json!({
            "client_id": "123.apps.googleusercontent.com",
            "client_secret": "GOCSPX-secret",
            "refresh_token": "1//0g_refresh_tok"
        })
        .to_string();

        oauth_client
            .upsert_connection(
                &GscConnection {
                    id: new_uuid_v7(),
                    product_id: northstar.id.clone(),
                    property_url: "sc-domain:northstar.example".to_string(),
                    auth_mode: GscAuthMode::Oauth,
                    account_email: Some("seo@northstar.example".to_string()),
                    secret_ref: "gsc_oauth_northstar".to_string(),
                    last_synced_at: None,
                    last_error: None,
                    created_at: now_utc_iso(),
                    updated_at: now_utc_iso(),
                },
                Some(&oauth_creds),
            )
            .await
            .unwrap();

        let northstar_metrics = oauth_client.sync_28d_metrics(&northstar.id).await.unwrap();
        assert_eq!(northstar_metrics.len(), 1);
        assert_eq!(
            northstar_metrics[0].page_url,
            "https://northstar.example/blog/linkedin-automation"
        );

        let oauth_reqs = oauth_server.received_requests().await.unwrap();
        let oauth_tok_req = oauth_reqs.iter().find(|r| r.url.path() == "/token").unwrap();
        let oauth_form: HashMap<String, String> = url::form_urlencoded::parse(&oauth_tok_req.body)
            .into_owned()
            .collect();
        assert_eq!(
            oauth_form.get("grant_type").map(String::as_str),
            Some("refresh_token")
        );
        assert_eq!(
            oauth_form.get("refresh_token").map(String::as_str),
            Some("1//0g_refresh_tok")
        );

        // Verify sync failure records `last_error` on `gsc_connections`
        let failing_server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/token"))
            .respond_with(ResponseTemplate::new(401).set_body_string("invalid_grant"))
            .mount(&failing_server)
            .await;
        let failing_client = GscClient::new(pool.clone(), vault.clone())
            .with_api_base_url(format!("{}/gsc", failing_server.uri()))
            .with_token_url(format!("{}/token", failing_server.uri()));
        assert!(failing_client.sync_28d_metrics(&northstar.id).await.is_err());
        let conn_after_err = failing_client
            .get_connection(&northstar.id)
            .await
            .unwrap()
            .unwrap();
        assert!(
            conn_after_err
                .last_error
                .as_deref()
                .unwrap_or("")
                .contains("401")
        );

        // Delete connection cleans DB + Vault secret
        oauth_client.delete_connection(&northstar.id).await.unwrap();
        assert!(oauth_client.get_connection(&northstar.id).await.unwrap().is_none());
        assert!(vault.get_secret("gsc_oauth_northstar").unwrap().is_none());
    }

    #[tokio::test]
    async fn composio_auth_mode_syncs_gsc_metrics_without_vault_secrets_and_reads_stored_output_files()
    {
        let tmp = tempfile::tempdir().unwrap();
        let db_path = tmp.path().join("composio_gsc.db");
        let pool = init_pool(&db_path).await.unwrap();
        let vault = Arc::new(Vault::new_file(tmp.path().join("secrets.vault"), b"master-key"));

        let prod_repo = ProductRepo::new(pool.clone());
        let northstar = Product::new_default("Northstar", "https://northstar.example");
        prod_repo.upsert(&northstar).await.unwrap();

        let page_out = tmp.path().join("composio_page_out.json");
        let pq_out = tmp.path().join("composio_pq_out.json");
        std::fs::write(
            &page_out,
            json!({
                "successful": true,
                "data": {
                    "rows": [
                        {
                            "keys": ["https://www.northstar.example/features/ai-columns"],
                            "clicks": 4.0,
                            "impressions": 65.0,
                            "ctr": 0.0615,
                            "position": 17.6
                        }
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();
        std::fs::write(
            &pq_out,
            json!({
                "successful": true,
                "data": {
                    "rows": [
                        {
                            "keys": ["https://www.northstar.example/features/ai-columns", "ai columns gtm table"],
                            "clicks": 4.0,
                            "impressions": 65.0,
                            "ctr": 0.0615,
                            "position": 17.6
                        }
                    ]
                }
            })
            .to_string(),
        )
        .unwrap();

        let mock_composio = {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let script = tmp.path().join("mock_composio.sh");
                let body = format!(
                    "#!/bin/sh\necho '  Update available: 0.4.3 -> 0.6.9'\ncat <<'EOF'\n{}\nEOF\n",
                    json!({
                        "successful": true,
                        "parallel": true,
                        "results": [
                            {
                                "slug": "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
                                "successful": true,
                                "storedInFile": true,
                                "outputFilePath": page_out.to_string_lossy()
                            },
                            {
                                "slug": "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
                                "successful": true,
                                "storedInFile": true,
                                "outputFilePath": pq_out.to_string_lossy()
                            }
                        ]
                    })
                );
                std::fs::write(&script, body).unwrap();
                let mut perms = std::fs::metadata(&script).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&script, perms).unwrap();
                script
            }
            #[cfg(windows)]
            {
                let script = tmp.path().join("mock_composio.cmd");
                let payload = json!({
                    "successful": true,
                    "parallel": true,
                    "results": [
                        {
                            "slug": "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
                            "successful": true,
                            "storedInFile": true,
                            "outputFilePath": page_out.to_string_lossy()
                        },
                        {
                            "slug": "GOOGLE_SEARCH_CONSOLE_SEARCH_ANALYTICS_QUERY",
                            "successful": true,
                            "storedInFile": true,
                            "outputFilePath": pq_out.to_string_lossy()
                        }
                    ]
                })
                .to_string();
                let json_resp = tmp.path().join("resp.json");
                std::fs::write(&json_resp, payload).unwrap();
                std::fs::write(
                    &script,
                    format!("@echo off\r\ntype \"{}\"\r\n", json_resp.display()),
                )
                .unwrap();
                script
            }
        };

        let gsc = GscClient::new(pool.clone(), vault.clone()).with_composio_binary(mock_composio);
        let saved = gsc
            .upsert_connection(
                &GscConnection {
                    id: new_uuid_v7(),
                    product_id: northstar.id.clone(),
                    property_url: "sc-domain:northstar.example".to_string(),
                    auth_mode: GscAuthMode::Composio,
                    account_email: Some("owner@example.com".to_string()),
                    secret_ref: String::new(),
                    last_synced_at: None,
                    last_error: None,
                    created_at: now_utc_iso(),
                    updated_at: now_utc_iso(),
                },
                None,
            )
            .await
            .unwrap();
        assert_eq!(saved.auth_mode, GscAuthMode::Composio);
        assert_eq!(saved.secret_ref, "composio_cli");

        let synced = gsc.sync_28d_metrics(&northstar.id).await.unwrap();
        assert_eq!(synced.len(), 1);
        assert_eq!(
            synced[0].page_url,
            "https://www.northstar.example/features/ai-columns"
        );
        assert_eq!(synced[0].impressions, 65);
        assert!(synced[0].top_queries_json.contains("ai columns gtm table"));
    }
}
