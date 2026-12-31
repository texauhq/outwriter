use std::fmt;
use std::str::FromStr;

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::EngineError;

pub fn new_uuid_v7() -> String {
    Uuid::now_v7().to_string()
}

pub fn now_utc_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VaultMode {
    #[serde(rename = "keyring")]
    Keyring,
    #[serde(rename = "file", alias = "encrypted_file")]
    EncryptedFile,
}

impl VaultMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Keyring => "keyring",
            Self::EncryptedFile => "file",
        }
    }
}

impl fmt::Display for VaultMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for VaultMode {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "keyring" => Ok(Self::Keyring),
            "file" | "encrypted_file" => Ok(Self::EncryptedFile),
            other => Err(EngineError::Validation(format!(
                "invalid vault_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSettings {
    pub singleton_id: i64,
    pub scheduler_enabled: bool,
    pub max_concurrent_clis: i64,
    pub cli_paths_json: String,
    #[serde(default = "default_empty_json_object")]
    pub model_config_json: String,
    pub vault_mode: VaultMode,
}

impl Default for MachineSettings {
    fn default() -> Self {
        Self {
            singleton_id: 1,
            scheduler_enabled: false,
            max_concurrent_clis: 2,
            cli_paths_json: "{}".to_string(),
            model_config_json: "{}".to_string(),
            vault_mode: VaultMode::EncryptedFile,
        }
    }
}

fn default_empty_json_object() -> String {
    "{}".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Product {
    pub id: String,
    pub name: String,
    pub website_url: String,
    pub blog_path_prefixes_json: String,
    pub language: String,
    pub country: String,
    pub description_md: String,
    pub brand_color: String,
    #[serde(default)]
    pub design_md: String,
    #[serde(default = "default_empty_json_object")]
    pub design_tokens_json: String,
    pub tone_and_style: String,
    pub style_sample_articles_json: String,
    pub global_article_instructions: String,
    pub global_keyword_instructions: String,
    pub auto_keywords_enabled: bool,
    pub auto_publish_enabled: bool,
    pub publish_days_json: String,
    pub publish_hour_utc: i64,
    pub internal_links_count: i64,
    pub only_prioritized_links: bool,
    pub image_provider: String,
    pub image_style: String,
    pub featured_image_style: String,
    pub custom_image_preset_id: Option<String>,
    pub custom_featured_preset_id: Option<String>,
    pub toc_enabled: bool,
    pub video_enabled: bool,
    pub youtube_channel_url: Option<String>,
    pub cta_enabled: bool,
    pub infographics_enabled: bool,
    pub emojis_enabled: bool,
    pub mention_similar_products: bool,
    pub first_person_enabled: bool,
    pub asset_store_config_json: String,
    #[serde(default)]
    pub logo_light_path: Option<String>,
    #[serde(default)]
    pub logo_dark_path: Option<String>,
    #[serde(default)]
    pub logo_has_wordmark: bool,
    #[serde(default = "default_empty_json_object")]
    pub scalable_hubs_config_json: String,
    pub created_at: String,
    pub updated_at: String,
}

impl Product {
    pub fn new_default(name: &str, website_url: &str) -> Self {
        let now = now_utc_iso();
        Self {
            id: new_uuid_v7(),
            name: name.to_string(),
            website_url: website_url.to_string(),
            blog_path_prefixes_json: r#"["/blog/"]"#.to_string(),
            language: "en".to_string(),
            country: "US".to_string(),
            description_md: String::new(),
            brand_color: "#4a3fd6".to_string(),
            design_md: String::new(),
            design_tokens_json: "{}".to_string(),
            tone_and_style: "Informative".to_string(),
            style_sample_articles_json: "[]".to_string(),
            global_article_instructions: String::new(),
            global_keyword_instructions: String::new(),
            auto_keywords_enabled: false,
            auto_publish_enabled: false,
            publish_days_json: r#"["Tue","Fri"]"#.to_string(),
            publish_hour_utc: 7,
            internal_links_count: 3,
            only_prioritized_links: false,
            image_provider: "deterministic_svg".to_string(),
            image_style: "sketch".to_string(),
            featured_image_style: "signature".to_string(),
            custom_image_preset_id: None,
            custom_featured_preset_id: None,
            toc_enabled: true,
            video_enabled: false,
            youtube_channel_url: None,
            cta_enabled: true,
            infographics_enabled: true,
            emojis_enabled: false,
            mention_similar_products: false,
            first_person_enabled: false,
            asset_store_config_json: "{}".to_string(),
            logo_light_path: None,
            logo_dark_path: None,
            logo_has_wordmark: false,
            scalable_hubs_config_json: "{}".to_string(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    pub fn blog_path_prefixes(&self) -> Vec<String> {
        serde_json::from_str(&self.blog_path_prefixes_json)
            .unwrap_or_else(|_| vec!["/blog/".to_string()])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Competitor {
    pub id: String,
    pub product_id: String,
    pub name: String,
    pub domain: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetAudience {
    pub id: String,
    pub product_id: String,
    pub persona_name: String,
    pub description: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeSourceType {
    Website,
    Link,
    Document,
    PastedText,
}

impl KnowledgeSourceType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Website => "website",
            Self::Link => "link",
            Self::Document => "document",
            Self::PastedText => "pasted_text",
        }
    }
}

impl FromStr for KnowledgeSourceType {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "website" => Ok(Self::Website),
            "link" => Ok(Self::Link),
            "document" => Ok(Self::Document),
            "pasted_text" => Ok(Self::PastedText),
            other => Err(EngineError::Validation(format!(
                "invalid knowledge source_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KnowledgeSourceStatus {
    Queued,
    Processing,
    Ready,
    Failed,
}

impl KnowledgeSourceStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Processing => "processing",
            Self::Ready => "ready",
            Self::Failed => "failed",
        }
    }
}

impl FromStr for KnowledgeSourceStatus {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "queued" => Ok(Self::Queued),
            "processing" => Ok(Self::Processing),
            "ready" => Ok(Self::Ready),
            "failed" => Ok(Self::Failed),
            other => Err(EngineError::Validation(format!(
                "invalid knowledge source status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeSource {
    pub id: String,
    pub product_id: String,
    pub source_type: KnowledgeSourceType,
    pub title: String,
    pub url_or_path: String,
    pub raw_text: String,
    pub content_hash: String,
    pub status: KnowledgeSourceStatus,
    pub error_message: Option<String>,
    pub last_read_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactCategory {
    HowWeWork,
    PoliciesTerms,
    OfferPrices,
    ProductsServices,
    CredentialsProof,
    ServiceArea,
    CustomersSay,
    Founder,
    Stories,
}

impl FactCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HowWeWork => "how_we_work",
            Self::PoliciesTerms => "policies_terms",
            Self::OfferPrices => "offer_prices",
            Self::ProductsServices => "products_services",
            Self::CredentialsProof => "credentials_proof",
            Self::ServiceArea => "service_area",
            Self::CustomersSay => "customers_say",
            Self::Founder => "founder",
            Self::Stories => "stories",
        }
    }
}

impl FromStr for FactCategory {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "how_we_work" => Ok(Self::HowWeWork),
            "policies_terms" => Ok(Self::PoliciesTerms),
            "offer_prices" => Ok(Self::OfferPrices),
            "products_services" => Ok(Self::ProductsServices),
            "credentials_proof" => Ok(Self::CredentialsProof),
            "service_area" => Ok(Self::ServiceArea),
            "customers_say" => Ok(Self::CustomersSay),
            "founder" => Ok(Self::Founder),
            "stories" => Ok(Self::Stories),
            other => Err(EngineError::Validation(format!(
                "invalid fact category: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnowledgeFact {
    pub id: String,
    pub product_id: String,
    pub source_id: Option<String>,
    pub category: FactCategory,
    pub claim_text: String,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DemandTier {
    High,
    Medium,
    LongTail,
}

impl DemandTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::LongTail => "long_tail",
        }
    }
}

impl FromStr for DemandTier {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "high" => Ok(Self::High),
            "medium" => Ok(Self::Medium),
            "long_tail" => Ok(Self::LongTail),
            other => Err(EngineError::Validation(format!(
                "invalid demand_tier: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeSource {
    Gsc,
    AutocompleteSerp,
    ExternalApi,
}

impl VolumeSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Gsc => "gsc",
            Self::AutocompleteSerp => "autocomplete_serp",
            Self::ExternalApi => "external_api",
        }
    }
}

impl FromStr for VolumeSource {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "gsc" => Ok(Self::Gsc),
            "autocomplete_serp" => Ok(Self::AutocompleteSerp),
            "external_api" => Ok(Self::ExternalApi),
            other => Err(EngineError::Validation(format!(
                "invalid volume_source: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArticleType {
    Guide,
    List,
}

impl ArticleType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Guide => "guide",
            Self::List => "list",
        }
    }
}

impl FromStr for ArticleType {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "guide" => Ok(Self::Guide),
            "list" => Ok(Self::List),
            other => Err(EngineError::Validation(format!(
                "invalid article_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArticleSubtype {
    HowTo,
    Explainer,
    Comparison,
    Reference,
    Roundup,
    Resources,
    Examples,
}

impl ArticleSubtype {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::HowTo => "how_to",
            Self::Explainer => "explainer",
            Self::Comparison => "comparison",
            Self::Reference => "reference",
            Self::Roundup => "roundup",
            Self::Resources => "resources",
            Self::Examples => "examples",
        }
    }
}

impl FromStr for ArticleSubtype {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "how_to" => Ok(Self::HowTo),
            "explainer" => Ok(Self::Explainer),
            "comparison" => Ok(Self::Comparison),
            "reference" => Ok(Self::Reference),
            "roundup" => Ok(Self::Roundup),
            "resources" => Ok(Self::Resources),
            "examples" => Ok(Self::Examples),
            other => Err(EngineError::Validation(format!(
                "invalid article_subtype: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetLength {
    Auto,
    Short,
    Medium,
    Long,
    Comprehensive,
}

impl TargetLength {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Short => "short",
            Self::Medium => "medium",
            Self::Long => "long",
            Self::Comprehensive => "comprehensive",
        }
    }
}

impl FromStr for TargetLength {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "auto" => Ok(Self::Auto),
            "short" => Ok(Self::Short),
            "medium" => Ok(Self::Medium),
            "long" => Ok(Self::Long),
            "comprehensive" => Ok(Self::Comprehensive),
            other => Err(EngineError::Validation(format!(
                "invalid target_length: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeywordGenerationSource {
    Competitor,
    Audience,
    Playbook,
    Chat,
    Gsc,
}

impl KeywordGenerationSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Competitor => "competitor",
            Self::Audience => "audience",
            Self::Playbook => "playbook",
            Self::Chat => "chat",
            Self::Gsc => "gsc",
        }
    }
}

impl FromStr for KeywordGenerationSource {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "competitor" => Ok(Self::Competitor),
            "audience" => Ok(Self::Audience),
            "playbook" => Ok(Self::Playbook),
            "chat" => Ok(Self::Chat),
            "gsc" => Ok(Self::Gsc),
            other => Err(EngineError::Validation(format!(
                "invalid generation_source: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ContentCollection {
    #[default]
    Blog,
    Glossary,
    Alternatives,
    Comparison,
    Templates,
    UseCases,
    Integrations,
    Playbooks,
    Pricing,
}

impl ContentCollection {
    pub const ALL_SCALABLE_HUBS: [ContentCollection; 8] = [
        ContentCollection::Glossary,
        ContentCollection::Alternatives,
        ContentCollection::Comparison,
        ContentCollection::Templates,
        ContentCollection::UseCases,
        ContentCollection::Integrations,
        ContentCollection::Playbooks,
        ContentCollection::Pricing,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Blog => "blog",
            Self::Glossary => "glossary",
            Self::Alternatives => "alternatives",
            Self::Comparison => "comparison",
            Self::Templates => "templates",
            Self::UseCases => "use_cases",
            Self::Integrations => "integrations",
            Self::Playbooks => "playbooks",
            Self::Pricing => "pricing",
        }
    }
}

impl fmt::Display for ContentCollection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ContentCollection {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "blog" | "" => Ok(Self::Blog),
            "glossary" => Ok(Self::Glossary),
            "alternatives" => Ok(Self::Alternatives),
            "comparison" => Ok(Self::Comparison),
            "templates" => Ok(Self::Templates),
            "use_cases" | "use-cases" => Ok(Self::UseCases),
            "integrations" => Ok(Self::Integrations),
            "playbooks" => Ok(Self::Playbooks),
            "pricing" => Ok(Self::Pricing),
            other => Err(EngineError::Validation(format!(
                "invalid content_collection: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordRecord {
    pub id: String,
    pub product_id: String,
    pub keyword: String,
    pub search_volume: Option<i64>,
    pub demand_tier: DemandTier,
    pub difficulty: i64,
    pub opportunity_score: i64,
    pub volume_source: VolumeSource,
    pub article_type: ArticleType,
    pub article_subtype: ArticleSubtype,
    pub target_length: TargetLength,
    pub quality_questions_json: String,
    pub generation_source: KeywordGenerationSource,
    pub generation_context: String,
    #[serde(default)]
    pub content_collection: ContentCollection,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduledKeywordStatus {
    Scheduled,
    Generating,
    Completed,
    AlreadyLive,
    Failed,
    Disabled,
}

impl ScheduledKeywordStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Scheduled => "scheduled",
            Self::Generating => "generating",
            Self::Completed => "completed",
            Self::AlreadyLive => "already_live",
            Self::Failed => "failed",
            Self::Disabled => "disabled",
        }
    }
}

impl FromStr for ScheduledKeywordStatus {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "scheduled" => Ok(Self::Scheduled),
            "generating" => Ok(Self::Generating),
            "completed" => Ok(Self::Completed),
            "already_live" => Ok(Self::AlreadyLive),
            "failed" => Ok(Self::Failed),
            "disabled" => Ok(Self::Disabled),
            other => Err(EngineError::Validation(format!(
                "invalid scheduled keyword status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduledKeyword {
    pub id: String,
    pub product_id: String,
    pub keyword: String,
    pub search_volume: Option<i64>,
    pub demand_tier: DemandTier,
    pub difficulty: i64,
    pub opportunity_score: i64,
    pub volume_source: VolumeSource,
    pub article_type: ArticleType,
    pub article_subtype: ArticleSubtype,
    pub target_length: TargetLength,
    pub quality_questions_json: String,
    pub generation_source: KeywordGenerationSource,
    pub generation_context: String,
    pub utc_scheduled_date: String,
    pub slot_index: i64,
    pub quality_answers_json: String,
    pub status: ScheduledKeywordStatus,
    pub article_id: Option<String>,
    pub error_message: Option<String>,
    #[serde(default)]
    pub hold_for_human_review: bool,
    #[serde(default)]
    pub content_collection: ContentCollection,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordChatConversation {
    pub id: String,
    pub product_id: String,
    pub title: String,
    pub playbook_id: Option<String>,
    pub messages_json: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatMessageRole {
    System,
    User,
    Assistant,
    Tool,
}

impl ChatMessageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

impl FromStr for ChatMessageRole {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "system" => Ok(Self::System),
            "user" => Ok(Self::User),
            "assistant" => Ok(Self::Assistant),
            "tool" => Ok(Self::Tool),
            other => Err(EngineError::Validation(format!(
                "invalid chat message role: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeywordChatMessage {
    pub id: String,
    pub conversation_id: String,
    pub product_id: String,
    pub role: ChatMessageRole,
    pub content: String,
    pub tool_payload_json: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkTarget {
    pub id: String,
    pub product_id: String,
    pub url: String,
    pub title: String,
    pub anchor_texts_json: String,
    pub is_prioritized: bool,
    pub is_manual: bool,
    pub source_domain: String,
    pub last_seen_at: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArticleStatus {
    Draft,
    HumanReview,
    Ready,
    Published,
    PublishFailed,
}

impl ArticleStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::HumanReview => "human_review",
            Self::Ready => "ready",
            Self::Published => "published",
            Self::PublishFailed => "publish_failed",
        }
    }
}

impl FromStr for ArticleStatus {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "draft" => Ok(Self::Draft),
            "human_review" => Ok(Self::HumanReview),
            "ready" => Ok(Self::Ready),
            "published" => Ok(Self::Published),
            "publish_failed" => Ok(Self::PublishFailed),
            other => Err(EngineError::Validation(format!(
                "invalid article status: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Article {
    pub id: String,
    pub product_id: String,
    pub scheduled_keyword_id: Option<String>,
    pub keyword: String,
    pub title: String,
    pub slug: String,
    pub meta_description: String,
    pub content_markdown: String,
    pub content_html: String,
    pub image_url: Option<String>,
    pub image_local_path: Option<String>,
    pub image_alt: String,
    pub tags_json: String,
    pub seo_score: i64,
    pub seo_breakdown_json: String,
    pub fact_audit_json: String,
    pub slop_lint_json: String,
    pub word_count: i64,
    pub status: ArticleStatus,
    pub published_at: Option<String>,
    pub publish_error: Option<String>,
    #[serde(default)]
    pub force_published: bool,
    #[serde(default)]
    pub force_published_at: Option<String>,
    #[serde(default)]
    pub content_collection: ContentCollection,
    #[serde(default)]
    pub target_path_prefix: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArticleRevision {
    pub id: String,
    pub article_id: String,
    pub product_id: String,
    pub revision_number: i64,
    pub reason: String,
    pub title: String,
    pub meta_description: String,
    pub content_markdown: String,
    pub seo_score: i64,
    pub fact_audit_json: String,
    pub slop_lint_json: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImagePresetKind {
    Body,
    Cover,
}

impl ImagePresetKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::Cover => "cover",
        }
    }
}

impl FromStr for ImagePresetKind {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "body" => Ok(Self::Body),
            "cover" => Ok(Self::Cover),
            other => Err(EngineError::Validation(format!(
                "invalid preset_kind: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImagePreset {
    pub id: String,
    pub product_id: String,
    pub preset_kind: ImagePresetKind,
    pub name: String,
    pub style_prompt: String,
    pub svg_layout_template: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GscAuthMode {
    Oauth,
    ServiceAccount,
    Composio,
}

impl GscAuthMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Oauth => "oauth",
            Self::ServiceAccount => "service_account",
            Self::Composio => "composio",
        }
    }
}

impl FromStr for GscAuthMode {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "oauth" => Ok(Self::Oauth),
            "service_account" => Ok(Self::ServiceAccount),
            "composio" => Ok(Self::Composio),
            other => Err(EngineError::Validation(format!(
                "invalid gsc auth_mode: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GscConnection {
    pub id: String,
    pub product_id: String,
    pub property_url: String,
    pub auth_mode: GscAuthMode,
    pub account_email: Option<String>,
    pub secret_ref: String,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GscPageMetric {
    pub product_id: String,
    pub page_url: String,
    pub clicks: i64,
    pub impressions: i64,
    pub ctr: f64,
    pub avg_position: f64,
    pub top_queries_json: String,
    pub synced_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementOpportunityType {
    StrikingDistance,
    LowCtr,
    ContentDecay,
}

impl ImprovementOpportunityType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::StrikingDistance => "striking_distance",
            Self::LowCtr => "low_ctr",
            Self::ContentDecay => "content_decay",
        }
    }
}

impl FromStr for ImprovementOpportunityType {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "striking_distance" => Ok(Self::StrikingDistance),
            "low_ctr" => Ok(Self::LowCtr),
            "content_decay" => Ok(Self::ContentDecay),
            other => Err(EngineError::Validation(format!(
                "invalid opportunity_type: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImprovementTaskStatus {
    Candidate,
    Scheduled,
    AwaitingReview,
    ApprovedPushed,
}

impl ImprovementTaskStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Candidate => "candidate",
            Self::Scheduled => "scheduled",
            Self::AwaitingReview => "awaiting_review",
            Self::ApprovedPushed => "approved_pushed",
        }
    }
}

impl FromStr for ImprovementTaskStatus {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "candidate" => Ok(Self::Candidate),
            "scheduled" => Ok(Self::Scheduled),
            "awaiting_review" => Ok(Self::AwaitingReview),
            "approved_pushed" => Ok(Self::ApprovedPushed),
            other => Err(EngineError::Validation(format!(
                "invalid improvement task status: {other}"
            ))),
        }
    }
}

pub type OpportunityType = ImprovementOpportunityType;
pub type ImprovementStatus = ImprovementTaskStatus;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImprovementTask {
    pub id: String,
    pub product_id: String,
    pub article_id: Option<String>,
    pub page_url: String,
    pub slug: String,
    pub opportunity_type: ImprovementOpportunityType,
    pub projected_clicks: i64,
    pub baseline_markdown: Option<String>,
    pub rewrite_brief_json: Option<String>,
    pub rewritten_markdown: Option<String>,
    pub rewritten_title: Option<String>,
    pub rewritten_meta: Option<String>,
    pub status: ImprovementTaskStatus,
    pub scheduled_for: Option<String>,
    #[serde(default)]
    pub is_manual: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationKind {
    OutrankWebhook,
    LocalMarkdown,
    Wordpress,
    Sanity,
    Payload,
}

impl IntegrationKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OutrankWebhook => "outrank_webhook",
            Self::LocalMarkdown => "local_markdown",
            Self::Wordpress => "wordpress",
            Self::Sanity => "sanity",
            Self::Payload => "payload",
        }
    }
}

impl FromStr for IntegrationKind {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "outrank_webhook" => Ok(Self::OutrankWebhook),
            "local_markdown" => Ok(Self::LocalMarkdown),
            "wordpress" => Ok(Self::Wordpress),
            "sanity" => Ok(Self::Sanity),
            "payload" => Ok(Self::Payload),
            other => Err(EngineError::Validation(format!(
                "invalid integration kind: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Integration {
    pub id: String,
    pub product_id: String,
    pub name: String,
    pub kind: IntegrationKind,
    pub config_json: String,
    pub secret_ref: Option<String>,
    pub handles_updates: bool,
    pub is_default: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCitationQuestion {
    pub id: String,
    pub product_id: String,
    pub question: String,
    pub persona: Option<String>,
    pub enabled: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CitationEngine {
    Claude,
    Codex,
    Gemini,
}

impl CitationEngine {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
        }
    }
}

impl FromStr for CitationEngine {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "gemini" => Ok(Self::Gemini),
            other => Err(EngineError::Validation(format!(
                "invalid citation engine: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiCitationRun {
    pub id: String,
    pub question_id: String,
    pub product_id: String,
    pub engine: CitationEngine,
    pub named_product: bool,
    pub competitors_named_json: String,
    pub cited_urls_json: String,
    pub answer_text: String,
    pub checked_at: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobRunState {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl JobRunState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

impl FromStr for JobRunState {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "queued" => Ok(Self::Queued),
            "running" => Ok(Self::Running),
            "completed" => Ok(Self::Completed),
            "failed" => Ok(Self::Failed),
            "cancelled" => Ok(Self::Cancelled),
            other => Err(EngineError::Validation(format!(
                "invalid job_run state: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobRun {
    pub id: String,
    pub job_type: String,
    pub product_id: Option<String>,
    pub target_id: Option<String>,
    pub state: JobRunState,
    pub stage: String,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub error_text: Option<String>,
}

fn default_schema_version() -> u32 {
    1
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceBundle {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub exported_at: String,
    pub product: Product,
    #[serde(default)]
    pub competitors: Vec<Competitor>,
    #[serde(default)]
    pub target_audiences: Vec<TargetAudience>,
    #[serde(default)]
    pub knowledge_sources: Vec<KnowledgeSource>,
    #[serde(default)]
    pub knowledge_facts: Vec<KnowledgeFact>,
    #[serde(default)]
    pub keywords_storage: Vec<KeywordRecord>,
    #[serde(default)]
    pub scheduled_keywords: Vec<ScheduledKeyword>,
    #[serde(default)]
    pub link_targets: Vec<LinkTarget>,
    #[serde(default)]
    pub image_presets: Vec<ImagePreset>,
    #[serde(default)]
    pub articles: Vec<Article>,
    #[serde(default)]
    pub integrations: Vec<Integration>,
    #[serde(default)]
    pub ai_citation_questions: Vec<AiCitationQuestion>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeStats {
    pub inserted: usize,
    pub updated: usize,
    pub skipped_older: usize,
}
