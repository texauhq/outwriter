import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

// =========================================================================
// Exact Rust DTO Contracts (snake_case fields matching serde serialization)
// =========================================================================

export type VaultMode = "keyring" | "file";

export interface LocalModelConfig {
  enabled: boolean;
  base_url: string;
  model: string;
}

export interface MachineModelConfig {
  preferred_provider: string;
  cli_models: Record<string, string>;
  local_model: LocalModelConfig;
}

export function parseMachineModelConfig(raw?: string | null): MachineModelConfig {
  const defaults: MachineModelConfig = {
    preferred_provider: "auto",
    cli_models: {},
    local_model: {
      enabled: false,
      base_url: "http://127.0.0.1:11434/v1",
      model: "",
    },
  };
  if (!raw || !raw.trim() || raw.trim() === "{}") {
    return defaults;
  }
  try {
    const parsed = JSON.parse(raw) as Partial<MachineModelConfig>;
    return {
      preferred_provider: parsed.preferred_provider || "auto",
      cli_models:
        parsed.cli_models && typeof parsed.cli_models === "object"
          ? parsed.cli_models
          : {},
      local_model: {
        enabled: Boolean(parsed.local_model?.enabled),
        base_url:
          parsed.local_model?.base_url || "http://127.0.0.1:11434/v1",
        model: parsed.local_model?.model || "",
      },
    };
  } catch {
    return defaults;
  }
}

export interface MachineSettings {
  singleton_id: number;
  scheduler_enabled: boolean;
  max_concurrent_clis: number;
  cli_paths_json: string;
  model_config_json?: string;
  vault_mode: VaultMode;
}

export interface AppUpdateInfo {
  available: boolean;
  current_version: string;
  version: string | null;
  body: string | null;
  pub_date: string | null;
}

export interface Product {
  id: string;
  name: string;
  website_url: string;
  blog_path_prefixes_json: string;
  language: string;
  country: string;
  description_md: string;
  brand_color: string;
  design_md?: string;
  design_tokens_json?: string;
  tone_and_style: string;
  style_sample_articles_json: string;
  global_article_instructions: string;
  global_keyword_instructions: string;
  auto_keywords_enabled: boolean;
  auto_publish_enabled: boolean;
  publish_days_json: string;
  publish_hour_utc: number;
  internal_links_count: number;
  only_prioritized_links: boolean;
  image_provider: string;
  image_style: string;
  featured_image_style: string;
  custom_image_preset_id: string | null;
  custom_featured_preset_id: string | null;
  toc_enabled: boolean;
  video_enabled: boolean;
  youtube_channel_url: string | null;
  cta_enabled: boolean;
  infographics_enabled: boolean;
  emojis_enabled: boolean;
  mention_similar_products: boolean;
  first_person_enabled: boolean;
  asset_store_config_json: string;
  logo_light_path?: string | null;
  logo_dark_path?: string | null;
  logo_has_wordmark?: boolean;
  scalable_hubs_config_json?: string;
  created_at: string;
  updated_at: string;
}

export interface Competitor {
  id: string;
  product_id: string;
  name: string;
  domain: string;
  created_at: string;
  updated_at: string;
}

export interface TargetAudience {
  id: string;
  product_id: string;
  persona_name: string;
  description: string;
  created_at: string;
  updated_at: string;
}

export type KnowledgeSourceType = "website" | "link" | "document" | "pasted_text";
export type KnowledgeSourceStatus = "queued" | "processing" | "ready" | "failed";

export interface KnowledgeSource {
  id: string;
  product_id: string;
  source_type: KnowledgeSourceType;
  title: string;
  url_or_path: string;
  raw_text: string;
  content_hash: string;
  status: KnowledgeSourceStatus;
  error_message: string | null;
  last_read_at: string | null;
  created_at: string;
  updated_at: string;
}

export type FactCategory =
  | "how_we_work"
  | "policies_terms"
  | "offer_prices"
  | "products_services"
  | "credentials_proof"
  | "service_area"
  | "customers_say"
  | "founder"
  | "stories";

export const FACT_CATEGORY_META: Record<
  FactCategory,
  { label: string; badgeClass: string; dotClass: string }
> = {
  how_we_work: {
    label: "How We Work",
    badgeClass: "bg-indigo-50 text-indigo-700 ring-indigo-200",
    dotClass: "bg-indigo-500",
  },
  policies_terms: {
    label: "Policies & Terms",
    badgeClass: "bg-slate-100 text-slate-700 ring-slate-200",
    dotClass: "bg-slate-500",
  },
  offer_prices: {
    label: "Offer & Prices",
    badgeClass: "bg-emerald-50 text-emerald-700 ring-emerald-200",
    dotClass: "bg-emerald-500",
  },
  products_services: {
    label: "Products & Services",
    badgeClass: "bg-blue-50 text-blue-700 ring-blue-200",
    dotClass: "bg-blue-500",
  },
  credentials_proof: {
    label: "Credentials & Proof",
    badgeClass: "bg-violet-50 text-violet-700 ring-violet-200",
    dotClass: "bg-violet-500",
  },
  service_area: {
    label: "Service Area",
    badgeClass: "bg-cyan-50 text-cyan-700 ring-cyan-200",
    dotClass: "bg-cyan-500",
  },
  customers_say: {
    label: "Customers Say",
    badgeClass: "bg-amber-50 text-amber-800 ring-amber-200",
    dotClass: "bg-amber-500",
  },
  founder: {
    label: "Founder",
    badgeClass: "bg-rose-50 text-rose-700 ring-rose-200",
    dotClass: "bg-rose-500",
  },
  stories: {
    label: "Stories",
    badgeClass: "bg-teal-50 text-teal-700 ring-teal-200",
    dotClass: "bg-teal-500",
  },
};

export const ALL_FACT_CATEGORIES: FactCategory[] = [
  "how_we_work",
  "policies_terms",
  "offer_prices",
  "products_services",
  "credentials_proof",
  "service_area",
  "customers_say",
  "founder",
  "stories",
];

export interface KnowledgeFact {
  id: string;
  product_id: string;
  source_id: string | null;
  category: FactCategory;
  claim_text: string;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface UpsertFactInput {
  id?: string | null;
  product_id: string;
  category: FactCategory;
  claim_text: string;
  enabled?: boolean;
}

export interface IngestSourceInput {
  id: string | null;
  product_id: string;
  source_type: KnowledgeSourceType;
  title: string | null;
  url_or_path: string | null;
  raw_text: string | null;
  force: boolean;
}

export interface IngestSummary {
  source: KnowledgeSource;
  skipped_unchanged: boolean;
  facts_added: number;
  facts_superseded: number;
  facts_deduplicated: number;
}

export interface RereadSummary {
  pages_discovered: number;
  pages_ingested: number;
  pages_skipped_unchanged: number;
  facts_added: number;
  facts_superseded: number;
}

export type DemandTier = "high" | "medium" | "long_tail";
export type VolumeSource = "gsc" | "autocomplete_serp" | "external_api";
export type ArticleType = "guide" | "list";
export type ArticleSubtype =
  | "how_to"
  | "explainer"
  | "comparison"
  | "reference"
  | "roundup"
  | "resources"
  | "examples";
export type TargetLength = "auto" | "short" | "medium" | "long" | "comprehensive";
export type KeywordGenerationSource =
  | "competitor"
  | "audience"
  | "playbook"
  | "chat"
  | "gsc";

export type ContentCollection =
  | "blog"
  | "glossary"
  | "alternatives"
  | "comparison"
  | "templates"
  | "use_cases"
  | "integrations"
  | "playbooks"
  | "pricing";

export interface KeywordRecord {
  id: string;
  product_id: string;
  keyword: string;
  search_volume: number | null;
  demand_tier: DemandTier;
  difficulty: number;
  opportunity_score: number;
  volume_source: VolumeSource;
  article_type: ArticleType;
  article_subtype: ArticleSubtype;
  target_length: TargetLength;
  quality_questions_json: string;
  generation_source: KeywordGenerationSource;
  generation_context: string;
  content_collection?: ContentCollection;
  target_path_prefix?: string | null;
  created_at: string;
  updated_at: string;
}

export type ScheduledKeywordStatus =
  | "scheduled"
  | "generating"
  | "completed"
  | "already_live"
  | "failed"
  | "disabled";

export interface ScheduledKeyword {
  id: string;
  product_id: string;
  keyword: string;
  search_volume: number | null;
  demand_tier: DemandTier;
  difficulty: number;
  opportunity_score: number;
  volume_source: VolumeSource;
  article_type: ArticleType;
  article_subtype: ArticleSubtype;
  target_length: TargetLength;
  quality_questions_json: string;
  generation_source: KeywordGenerationSource;
  generation_context: string;
  utc_scheduled_date: string;
  slot_index: number;
  quality_answers_json: string;
  status: ScheduledKeywordStatus;
  article_id: string | null;
  error_message: string | null;
  hold_for_human_review?: boolean;
  content_collection?: ContentCollection;
  target_path_prefix?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ScheduleKeywordInput {
  keyword: string;
  utc_scheduled_date: string;
  stored_keyword_id: string | null;
  search_volume: number | null;
  demand_tier: DemandTier;
  difficulty: number;
  opportunity_score: number;
  volume_source: VolumeSource;
  article_type: ArticleType;
  article_subtype: ArticleSubtype;
  target_length: TargetLength;
  quality_questions: string[];
  generation_source: KeywordGenerationSource;
  generation_context: string;
  roll_overflow_to_next_day?: boolean;
}

export interface ScheduleBatchResult {
  scheduled: ScheduledKeyword[];
  skipped_count: number;
  skipped_keywords: string[];
}

export interface PlaybookDto {
  id: string;
  title: string;
  description: string;
  personalize_with_competitors: boolean;
  rendered_prompt: string;
}

export interface KeywordChatConversation {
  id: string;
  product_id: string;
  title: string;
  playbook_id: string | null;
  messages_json: string;
  created_at: string;
  updated_at: string;
}

export type ChatMessageRole = "system" | "user" | "assistant" | "tool";

export interface KeywordChatMessage {
  id: string;
  conversation_id: string;
  product_id: string;
  role: ChatMessageRole;
  content: string;
  tool_payload_json: string | null;
  created_at: string;
  updated_at: string;
}

export interface ImprovementSuggestion {
  page_url: string;
  slug: string;
  opportunity_type: string;
  reason: string;
}

export interface ChatTurnResult {
  conversation_id: string;
  assistant_message: KeywordChatMessage;
  discovered_keywords: KeywordRecord[];
  scheduled_keywords: ScheduledKeyword[];
  skipped_schedule_count: number;
  unscheduled_keywords: KeywordRecord[];
  improvements: ImprovementSuggestion[];
}

export type ChatStreamEvent =
  | { type: "token"; data: string }
  | { type: "tool_start"; data: string }
  | { type: "keywords"; data: KeywordRecord[] }
  | { type: "scheduled"; data: ScheduledKeyword[] }
  | { type: "unscheduled"; data: KeywordRecord }
  | { type: "improvements"; data: ImprovementSuggestion[] }
  | { type: "done"; data: ChatTurnResult };

export interface KeywordChatEventPayload {
  product_id: string;
  conversation_id: string;
  event: ChatStreamEvent;
}

export interface SendKeywordChatRequest {
  product_id: string;
  conversation_id?: string | null;
  playbook_id?: string | null;
  user_message: string;
}

export interface LinkTarget {
  id: string;
  product_id: string;
  url: string;
  title: string;
  anchor_texts_json: string;
  is_prioritized: boolean;
  is_manual: boolean;
  source_domain: string;
  last_seen_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface ManualLinkTargetInput {
  id: string | null;
  product_id: string;
  url: string;
  title: string | null;
  anchor_texts: string[];
  is_prioritized: boolean;
}

export interface SitemapSyncSummary {
  sitemaps_fetched: number;
  urls_discovered: number;
  targets_inserted: number;
  targets_updated: number;
}

export type ArticleStatus =
  | "draft"
  | "human_review"
  | "ready"
  | "published"
  | "publish_failed";

export interface Article {
  id: string;
  product_id: string;
  scheduled_keyword_id: string | null;
  keyword: string;
  title: string;
  slug: string;
  meta_description: string;
  content_markdown: string;
  content_html: string;
  image_url: string | null;
  image_local_path: string | null;
  image_alt: string;
  tags_json: string;
  seo_score: number;
  seo_breakdown_json: string;
  fact_audit_json: string;
  slop_lint_json: string;
  word_count: number;
  status: ArticleStatus;
  published_at: string | null;
  publish_error: string | null;
  force_published?: boolean;
  force_published_at?: string | null;
  content_collection?: ContentCollection;
  target_path_prefix?: string | null;
  created_at: string;
  updated_at: string;
}

export interface ArticleRevision {
  id: string;
  article_id: string;
  product_id: string;
  revision_number: number;
  reason: string;
  title: string;
  meta_description: string;
  content_markdown: string;
  seo_score: number;
  fact_audit_json: string;
  slop_lint_json: string;
  created_at: string;
}

export interface FactViolation {
  quote: string;
  violated_fact_id?: string | null;
  explanation: string;
  fix: string;
}

export interface FactAuditReport {
  passed: boolean;
  violations: FactViolation[];
}

export type ScoreTier = "strong" | "fair" | "weak";

export interface CheckScore {
  key: string;
  label: string;
  earned_points: number;
  max_points: number;
  passed: boolean;
  detail: string;
}

export interface SeoScoreReport {
  score: number;
  raw_points: number;
  max_raw_points: number;
  tier: ScoreTier;
  word_count: number;
  checks: CheckScore[];
}

export type SlopViolationKind =
  | "banned_word"
  | "banned_phrase"
  | "heading_emoji"
  | "em_dash_limit"
  | "binary_contrast";

export type SlopLocation = "title" | "meta_description" | "heading" | "body";

export interface SlopViolation {
  kind: SlopViolationKind;
  location: SlopLocation;
  matched_text: string;
  message: string;
}

export interface SlopLintReport {
  passed: boolean;
  violations: SlopViolation[];
}

export interface SaveArticleEditsInput {
  title?: string;
  slug?: string;
  meta_description?: string;
  content_markdown?: string;
  image_alt?: string;
  image_url?: string;
  image_local_path?: string;
  tags?: string[];
  youtube_video_id?: string;
  status?: ArticleStatus;
  fact_audit?: FactAuditReport;
  reason: string;
}

export interface LiveScoreRequest {
  article_id?: string | null;
  product_id?: string | null;
  keyword: string;
  title: string;
  slug: string;
  meta_description: string;
  content_markdown: string;
  image_alt?: string | null;
  has_cover_image?: boolean | null;
  site_domains?: string[];
  competitor_domains?: string[];
  target_internal_links?: number;
  target_word_count_floor?: number;
}

export interface PipelineProgress {
  job_run_id: string;
  scheduled_keyword_id: string;
  stage_number: number;
  stage: string;
  message: string;
}

export type GscAuthMode = "oauth" | "service_account" | "composio";

export interface GscConnection {
  id: string;
  product_id: string;
  property_url: string;
  auth_mode: GscAuthMode;
  account_email: string | null;
  secret_ref: string;
  last_synced_at: string | null;
  last_error: string | null;
  created_at: string;
  updated_at: string;
}

export interface GscPageMetric {
  product_id: string;
  page_url: string;
  clicks: number;
  impressions: number;
  ctr: number;
  avg_position: number;
  top_queries_json: string;
  synced_at: string;
}

export type ImprovementOpportunityType =
  | "striking_distance"
  | "low_ctr"
  | "content_decay";
export type ImprovementTaskStatus =
  | "candidate"
  | "scheduled"
  | "awaiting_review"
  | "approved_pushed";

export interface ImprovementTask {
  id: string;
  product_id: string;
  article_id: string | null;
  page_url: string;
  slug: string;
  opportunity_type: ImprovementOpportunityType;
  projected_clicks: number;
  baseline_markdown: string | null;
  rewrite_brief_json: string | null;
  rewritten_markdown: string | null;
  rewritten_title: string | null;
  rewritten_meta: string | null;
  status: ImprovementTaskStatus;
  scheduled_for: string | null;
  created_at: string;
  updated_at: string;
}

export interface RewriteBrief {
  target_keyword: string;
  secondary_queries: string[];
  diagnosis: string;
  recommended_title: string;
  recommended_meta_description: string;
  sections_to_add_or_expand: string[];
  sections_to_tighten_or_remove: string[];
  fact_grounding_notes: string[];
  cta_and_internal_link_plan: string;
}

export type CitationEngine = "claude" | "codex" | "gemini";

export interface AiCitationQuestion {
  id: string;
  product_id: string;
  question: string;
  persona: string | null;
  enabled: boolean;
  created_at: string;
  updated_at: string;
}

export interface AiCitationRun {
  id: string;
  question_id: string;
  product_id: string;
  engine: CitationEngine;
  named_product: boolean;
  competitors_named_json: string;
  cited_urls_json: string;
  answer_text: string;
  checked_at: string;
}

export interface EngineRunCell {
  run_id: string;
  engine: CitationEngine;
  named_product: boolean;
  competitors_named: string[];
  cited_urls: string[];
  checked_at: string;
}

export interface QuestionCitationRow {
  question_id: string;
  question: string;
  persona: string | null;
  enabled: boolean;
  claude: EngineRunCell | null;
  codex: EngineRunCell | null;
  gemini: EngineRunCell | null;
}

export interface EngineShareSummary {
  engine: CitationEngine;
  total_runs: number;
  mentions_count: number;
  mention_rate: number;
}

export interface CitedListicleEntry {
  url: string;
  domain: string;
  engines: CitationEngine[];
  citation_count: number;
  product_mentioned_in_same_run: boolean;
}

export interface CitationSummaryMatrix {
  product_id: string;
  total_questions: number;
  rows: QuestionCitationRow[];
  per_engine: EngineShareSummary[];
  cited_listicles: CitedListicleEntry[];
}

export type IntegrationKind =
  | "outrank_webhook"
  | "local_markdown"
  | "wordpress"
  | "sanity"
  | "payload";

export interface BrandDesignTokens {
  theme_mode: string;
  canvas_bg: string;
  surface_bg: string;
  surface_alt_bg: string;
  border_color: string;
  grid_pattern: string;
  grid_color: string;
  primary_accent: string;
  secondary_accent: string;
  verified_accent: string;
  text_primary: string;
  text_secondary: string;
  heading_font: string;
  body_font: string;
  mono_font: string;
  badge_label: string;
  illustration_rules: string;
}

export interface DesignSystemSyncResult {
  product: Product;
  tokens: BrandDesignTokens;
  design_md: string;
  saved_file_path: string | null;
}

export interface Integration {
  id: string;
  product_id: string;
  name: string;
  kind: IntegrationKind;
  config_json: string;
  secret_ref: string | null;
  handles_updates: boolean;
  is_default: boolean;
  created_at: string;
  updated_at: string;
}

export type PublishMode = "create" | "update";

export interface PublishReceipt {
  integration_id: string;
  integration_kind: IntegrationKind;
  mode: PublishMode;
  delivered_at: string;
  remote_id: string | null;
  remote_url: string | null;
  status_code: number | null;
  local_paths: string[];
  message: string;
}

export type CliKind = "claude" | "codex" | "gemini";

export interface ProviderHealth {
  provider: CliKind;
  available: boolean;
  ready: boolean;
  binary_path: string | null;
  version: string | null;
  error: string | null;
}

export interface InstallCliOutcome {
  installed_path: string;
  target_dir: string;
  already_in_path: boolean;
  path_updated: boolean;
  shell_hint: string | null;
}

export interface TickSummary {
  ticked_at: string;
  scheduler_enabled: boolean;
  keywords_claimed: number;
  articles_generated: number;
  articles_published: number;
  skipped_already_live: number;
  keywords_failed: number;
  improvements_processed: number;
  improvements_failed: number;
  generated_article_ids: string[];
  published_article_ids: string[];
  already_live_keyword_ids: string[];
  processed_improvement_ids: string[];
  blocked_article_ids?: string[];
  errors: string[];
}

export interface ScalableHubConfig {
  enabled: boolean;
  dismissed: boolean;
  target_path_prefix?: string | null;
  integration_id?: string | null;
  cms_collection_override?: string | null;
  schema_status?: string | null;
  schema_verified_at?: string | null;
}

export type HubPresenceStatus = "active" | "recommended" | "dismissed";

export interface ScalableHubSummary {
  hub_id: ContentCollection;
  label: string;
  description: string;
  default_path_prefix: string;
  effective_path_prefix: string;
  playbook_id: string | null;
  research_prompt: string;
  status: HubPresenceStatus;
  recommended_reason: string | null;
  live_count: number;
  backlog_count: number;
  planned_count: number;
  in_review_count: number;
  human_review_count: number;
  needs_update_count: number;
  config: ScalableHubConfig;
}

export type ScalablePageStage =
  | "backlog"
  | "planned"
  | "in_review"
  | "human_review"
  | "live"
  | "needs_update";

export interface ScalablePageItem {
  id: string;
  source_kind: "stored_keyword" | "scheduled_keyword" | "article" | "crawled_url";
  hub_id: ContentCollection;
  title: string;
  keyword: string | null;
  url_or_path: string;
  stage: ScalablePageStage;
  status_label: string;
  scheduled_date: string | null;
  article_id: string | null;
  scheduled_keyword_id: string | null;
  improvement_task_id: string | null;
  gsc_clicks: number | null;
  gsc_impressions: number | null;
  gsc_avg_position: number | null;
  needs_update_reason: string | null;
  updated_at: string;
}

export interface ScalablePagesOverview {
  product_id: string;
  hubs: ScalableHubSummary[];
  items: ScalablePageItem[];
}

export interface QuickAddScalablePagesRequest {
  product_id: string;
  hub_id: ContentCollection;
  terms: string[];
  target_path_prefix?: string | null;
  schedule_on_calendar: boolean;
  start_date_utc?: string | null;
}

export interface QuickAddScalablePagesResult {
  added_to_backlog: number;
  scheduled: ScheduledKeyword[];
}

export type SchemaCheckStatus =
  | "verified"
  | "warning"
  | "missing_schema"
  | "auth_error"
  | "unconfigured";

export interface SchemaFieldCheck {
  field: string;
  status: string;
  detail: string;
}

export interface CmsSchemaCheckReport {
  integration_id: string | null;
  integration_kind: IntegrationKind | null;
  target_collection: string;
  status: SchemaCheckStatus;
  summary: string;
  checks: SchemaFieldCheck[];
  recommended_schema_snippet: string;
  setup_instructions: string[];
  checked_at: string;
}

export interface WorkspaceBundle {
  schema_version: number;
  exported_at: string;
  product: Product;
  competitors: Competitor[];
  target_audiences: TargetAudience[];
  knowledge_sources: KnowledgeSource[];
  knowledge_facts: KnowledgeFact[];
  keywords_storage: KeywordRecord[];
  scheduled_keywords: ScheduledKeyword[];
  link_targets: LinkTarget[];
  image_presets: unknown[];
  articles: Article[];
  integrations: Integration[];
  ai_citation_questions: AiCitationQuestion[];
}

export interface MergeStats {
  inserted: number;
  updated: number;
  skipped_older: number;
}

// =========================================================================
// Streaming Tool-Fence Stripper (Task 4 & Task 2 Ledger Contract)
// =========================================================================

const TOOL_FENCE_TAG = "outwriter-tool";

/**
 * Strips any completed, unclosed, or partially streamed ```outwriter-tool ... ```
 * fenced blocks from live token chunks so raw tool JSON never flashes in chat bubbles.
 */
export function stripOutwriterToolFences(raw: string): string {
  if (!raw) return "";

  let hadFence = false;
  // 1. Strip complete ```outwriter-tool ... ``` blocks
  let cleaned = raw.replace(/```outwriter-tool\b[\s\S]*?```/gi, () => {
    hadFence = true;
    return "";
  });

  // 2. Strip unclosed trailing ```outwriter-tool ... block
  cleaned = cleaned.replace(/```outwriter-tool\b[\s\S]*$/i, () => {
    hadFence = true;
    return "";
  });

  // 3. Strip partial trailing fence header while streaming (e.g. "```", "```out", "```outwriter-")
  const lastBackticks = cleaned.lastIndexOf("```");
  if (lastBackticks !== -1) {
    const tail = cleaned.slice(lastBackticks + 3);
    if (
      tail.length < TOOL_FENCE_TAG.length &&
      TOOL_FENCE_TAG.startsWith(tail.toLowerCase())
    ) {
      hadFence = true;
      cleaned = cleaned.slice(0, lastBackticks);
    }
  }

  cleaned = cleaned.replace(/\n{3,}/g, "\n\n");
  return hadFence ? cleaned.trimEnd() : cleaned;
}

// =========================================================================
// Runtime Environment Detection & Event Bus
// =========================================================================

export function formatError(err: unknown): string {
  if (err instanceof Error && err.message) return err.message;
  return String(err);
}

export function parseFactAuditFailClosed(raw: string | null | undefined): FactAuditReport {
  if (!raw || !raw.trim()) {
    return {
      passed: false,
      violations: [
        {
          quote: "",
          violated_fact_id: null,
          explanation: "Stored fact_audit_json is malformed and requires re-audit.",
          fix: "Regenerate or re-audit article facts before publishing.",
        },
      ],
    };
  }
  try {
    const parsed = JSON.parse(raw) as Partial<FactAuditReport>;
    if (typeof parsed?.passed === "boolean" && Array.isArray(parsed?.violations)) {
      return {
        passed: parsed.passed && parsed.violations.length === 0,
        violations: parsed.violations,
      };
    }
  } catch {
    // fall through to fail-closed report
  }
  return {
    passed: false,
    violations: [
      {
        quote: "",
        violated_fact_id: null,
        explanation: "Stored fact_audit_json is malformed and requires re-audit.",
        fix: "Regenerate or re-audit article facts before publishing.",
      },
    ],
  };
}

export function parseSlopLintFailClosed(raw: string | null | undefined): SlopLintReport {
  if (!raw || !raw.trim()) {
    return {
      passed: false,
      violations: [
        {
          kind: "banned_phrase",
          location: "body",
          matched_text: "malformed_slop_lint_json",
          message: "Stored slop_lint_json is malformed and requires re-linting.",
        },
      ],
    };
  }
  try {
    const parsed = JSON.parse(raw) as Partial<SlopLintReport>;
    if (typeof parsed?.passed === "boolean" && Array.isArray(parsed?.violations)) {
      return {
        passed: parsed.passed && parsed.violations.length === 0,
        violations: parsed.violations,
      };
    }
  } catch {
    // fall through to fail-closed report
  }
  return {
    passed: false,
    violations: [
      {
        kind: "banned_phrase",
        location: "body",
        matched_text: "malformed_slop_lint_json",
        message: "Stored slop_lint_json is malformed and requires re-linting.",
      },
    ],
  };
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

type MockEventMap = {
  "keyword-chat:event": KeywordChatEventPayload;
  "pipeline:progress": PipelineProgress;
  "scheduler:tick": TickSummary;
  "machine-settings:updated": MachineSettings;
};

const mockListeners: {
  [K in keyof MockEventMap]: Set<(payload: MockEventMap[K]) => void>;
} = {
  "keyword-chat:event": new Set(),
  "pipeline:progress": new Set(),
  "scheduler:tick": new Set(),
  "machine-settings:updated": new Set(),
};

export function emitMockEvent<K extends keyof MockEventMap>(
  eventName: K,
  payload: MockEventMap[K]
): void {
  for (const listener of mockListeners[eventName]) {
    listener(payload);
  }
}

export async function subscribeDesktopEvent<K extends keyof MockEventMap>(
  eventName: K,
  handler: (payload: MockEventMap[K]) => void
): Promise<() => void> {
  if (isTauriRuntime()) {
    const unlisten = await listen<MockEventMap[K]>(eventName, (ev) => {
      handler(ev.payload);
    });
    return unlisten;
  }
  mockListeners[eventName].add(handler);
  return () => {
    mockListeners[eventName].delete(handler);
  };
}

// =========================================================================
// Local Deterministic 14-Check SEO Scorer & Slop Linter (Headless / Fallback)
// =========================================================================

const STOPWORDS = new Set([
  "a",
  "an",
  "and",
  "are",
  "as",
  "at",
  "be",
  "by",
  "for",
  "from",
  "how",
  "in",
  "into",
  "is",
  "it",
  "of",
  "on",
  "or",
  "that",
  "the",
  "their",
  "this",
  "to",
  "vs",
  "what",
  "when",
  "where",
  "which",
  "who",
  "why",
  "with",
  "your",
]);

const HARD_BANNED_WORDS = [
  "delve",
  "foster",
  "leverage",
  "utilize",
  "facilitate",
  "empower",
  "streamline",
  "robust",
  "cutting-edge",
  "paradigm shift",
  "game changer",
  "this is huge",
  "this changes everything",
  "tapestry",
  "realm",
  "beacon",
  "multifaceted",
  "meticulous",
  "intricate",
  "paramount",
  "transformative",
  "elevate",
  "embark",
  "supercharge",
  "harness",
  "ever-evolving",
];

const HARD_BANNED_PHRASES = [
  "it's worth noting",
  "it's important to note",
  "at the end of the day",
  "in today's world",
  "in the age of",
  "in the world of",
  "let's dive in",
  "in this article",
  "here's the thing",
  "let me be clear",
  "what most people get wrong",
  "here's what nobody tells you",
  "stands as a testament",
  "marks a pivotal moment",
  "plays a vital role",
  "underscores its significance",
  "in conclusion,",
  "ultimately,",
];

function extractTokens(text: string): string[] {
  return (text.toLowerCase().match(/[a-z0-9]+/g) ?? []).filter(
    (t) => !STOPWORDS.has(t)
  );
}

function computeLocalSeoScore(req: LiveScoreRequest): SeoScoreReport {
  const kwLower = req.keyword.trim().toLowerCase();
  const kwTokens = extractTokens(kwLower);
  const titleLower = req.title.trim().toLowerCase();
  const metaLower = req.meta_description.trim().toLowerCase();
  const slugLower = req.slug.trim().toLowerCase();
  const body = req.content_markdown ?? "";

  const words = body
    .replace(/```[\s\S]*?```/g, " ")
    .split(/\s+/)
    .filter((w) => /[a-zA-Z0-9]/.test(w));
  const wordCount = words.length;
  const floor = req.target_word_count_floor ?? 1500;
  const targetInternal = req.target_internal_links ?? 3;

  const headingMatches = [...body.matchAll(/^(#{1,6})\s+(.+)$/gm)];
  const h2h3 = headingMatches.filter(
    (m) => m[1].length === 2 || m[1].length === 3
  );

  const linkUrls = [...body.matchAll(/\[[^\]]+\]\((https?:\/\/[^)\s]+)\)/g)].map(
    (m) => m[1]
  );
  const siteHosts = (req.site_domains ?? ["acmeapi.example", "northstar.example"]).map((d) =>
    d.replace(/^https?:\/\//, "").replace(/\/.*$/, "").toLowerCase()
  );
  const compHosts = (req.competitor_domains ?? []).map((d) =>
    d.replace(/^https?:\/\//, "").replace(/\/.*$/, "").toLowerCase()
  );

  const internalSet = new Set<string>();
  const externalSet = new Set<string>();
  for (const u of linkUrls) {
    try {
      const host = new URL(u).hostname.toLowerCase();
      if (siteHosts.some((sh) => host === sh || host.endsWith(`.${sh}`))) {
        internalSet.add(u);
      } else if (!compHosts.some((ch) => host === ch || host.endsWith(`.${ch}`))) {
        externalSet.add(u);
      }
    } catch {
      // ignore invalid URL
    }
  }

  const allTokensIn = (hay: string) =>
    kwTokens.length > 0 && kwTokens.every((t) => hay.includes(t));

  // 1. keywordInTitle (12)
  const kwInTitlePts =
    kwLower && titleLower.includes(kwLower)
      ? 12
      : allTokensIn(titleLower)
        ? 6
        : 0;

  // 2. wordCount (12)
  const wordCountPts =
    wordCount >= floor
      ? 12
      : wordCount >= floor * 0.5
        ? Math.round((12 * wordCount) / floor)
        : 0;

  // 3. internalLinks (10)
  const internalCount = internalSet.size;
  const internalPts =
    internalCount >= targetInternal
      ? 10
      : internalCount >= 1
        ? Math.round((10 * internalCount) / targetInternal)
        : 0;

  // 4. titleLength (8)
  const tLen = req.title.trim().length;
  const titleLenPts =
    tLen >= 30 && tLen <= 65 ? 8 : (tLen >= 20 && tLen <= 29) || (tLen >= 66 && tLen <= 75) ? 4 : 0;

  // 5. metaLength (8)
  const mLen = req.meta_description.trim().length;
  const metaLenPts =
    mLen >= 120 && mLen <= 160
      ? 8
      : (mLen >= 80 && mLen <= 119) || (mLen >= 161 && mLen <= 180)
        ? 4
        : 0;

  // 6. keywordInIntro (8)
  const introLower = words.slice(0, 150).join(" ").toLowerCase();
  const kwInIntroPts =
    kwLower && introLower.includes(kwLower)
      ? 8
      : allTokensIn(introLower)
        ? 4
        : 0;

  // 7. headingCount (8)
  const hCount = h2h3.length;
  const headingCountPts = hCount >= 5 && hCount <= 24 ? 8 : hCount >= 3 && hCount <= 4 ? 4 : 0;

  // 8. sectionDepth (8)
  const h2Sections = body.split(/^##\s+/m).slice(1);
  const secCounts = h2Sections.map(
    (s) => s.split(/\s+/).filter((w) => /[a-zA-Z0-9]/.test(w)).length
  );
  const meanSec =
    secCounts.length > 0
      ? secCounts.reduce((a, b) => a + b, 0) / secCounts.length
      : 0;
  const shortSecs = secCounts.filter((c) => c < 60).length;
  const sectionDepthPts =
    secCounts.length > 0 && meanSec >= 150 && meanSec <= 450 && shortSecs === 0
      ? 8
      : secCounts.length > 0 && meanSec >= 100 && meanSec <= 550 && shortSecs <= 1
        ? 4
        : 0;

  // 9. externalLinks (8)
  const extCount = externalSet.size;
  const extPts = extCount >= 2 ? 8 : extCount === 1 ? 4 : 0;

  // 10. keywordInMeta (6)
  const kwInMetaPts =
    kwLower && metaLower.includes(kwLower)
      ? 6
      : allTokensIn(metaLower)
        ? 3
        : 0;

  // 11. keywordInHeadings (6)
  const matchedHeadings = h2h3.filter((h) => {
    const hl = h[2].toLowerCase();
    return (kwLower && hl.includes(kwLower)) || allTokensIn(hl);
  }).length;
  const kwInHeadingsPts =
    h2h3.length > 0 && matchedHeadings >= 1 && matchedHeadings <= Math.ceil(h2h3.length * 0.5)
      ? 6
      : matchedHeadings >= 1
        ? 3
        : 0;

  // 12. keywordInSlug (4)
  const matchedSlugTokens = kwTokens.filter((t) => slugLower.includes(t)).length;
  const kwInSlugPts =
    slugLower.length > 0 &&
    slugLower.length <= 75 &&
    kwTokens.length > 0 &&
    matchedSlugTokens === kwTokens.length
      ? 4
      : kwTokens.length > 0 && matchedSlugTokens / kwTokens.length >= 0.6
        ? 2
        : 0;

  // 13. headingHierarchy (4)
  const levels = headingMatches.map((m) => m[1].length);
  const headingTexts = headingMatches.map((m) => m[2].trim().toLowerCase());
  const uniqueTexts = new Set(headingTexts);
  let hierarchyOk =
    levels.length > 0 && levels[0] === 2 && uniqueTexts.size === headingTexts.length;
  for (let i = 1; i < levels.length; i += 1) {
    if (levels[i] === 1 || levels[i] > levels[i - 1] + 1) {
      hierarchyOk = false;
    }
  }
  const hierarchyPts = hierarchyOk ? 4 : 0;

  // 14. imageAlts (4)
  const inlineImgs = [...body.matchAll(/!\[([^\]]*)\]\([^)]+\)/g)].map((m) =>
    m[1].trim()
  );
  const alts: string[] = [];
  if (req.has_cover_image ?? Boolean(req.image_alt)) {
    alts.push((req.image_alt ?? "").trim());
  }
  alts.push(...inlineImgs);
  const validAlts = alts.filter((a) => a.length >= 10 && a.length <= 140).length;
  const imageAltsPts =
    alts.length > 0 ? Math.round((4 * validAlts) / alts.length) : 0;

  const mk = (
    key: string,
    label: string,
    earned: number,
    max: number,
    detail: string
  ): CheckScore => ({
    key,
    label,
    earned_points: earned,
    max_points: max,
    passed: earned === max,
    detail,
  });

  const checks: CheckScore[] = [
    mk("keywordInTitle", "Keyword in Title", kwInTitlePts, 12, `${kwInTitlePts}/12 pts`),
    mk("wordCount", "Word Count", wordCountPts, 12, `${wordCount} / ${floor} words`),
    mk(
      "internalLinks",
      "Internal Links",
      internalPts,
      10,
      `${internalCount} / ${targetInternal} links`
    ),
    mk("titleLength", "Title Length (30-65)", titleLenPts, 8, `${tLen} chars`),
    mk("metaLength", "Meta Description (120-160)", metaLenPts, 8, `${mLen} chars`),
    mk("keywordInIntro", "Keyword in First 150 Words", kwInIntroPts, 8, `${kwInIntroPts}/8 pts`),
    mk("headingCount", "H2 + H3 Heading Count (5-24)", headingCountPts, 8, `${hCount} headings`),
    mk(
      "sectionDepth",
      "Section Depth (150-450 avg)",
      sectionDepthPts,
      8,
      `${Math.round(meanSec)} avg words/H2`
    ),
    mk("externalLinks", "External Authority Links (>= 2)", extPts, 8, `${extCount} outbound`),
    mk("keywordInMeta", "Keyword in Meta Description", kwInMetaPts, 6, `${kwInMetaPts}/6 pts`),
    mk(
      "keywordInHeadings",
      "Keyword in H2/H3 Headings",
      kwInHeadingsPts,
      6,
      `${matchedHeadings} matched`
    ),
    mk("keywordInSlug", "Keyword Tokens in Slug", kwInSlugPts, 4, `/${req.slug}`),
    mk(
      "headingHierarchy",
      "Clean Heading Hierarchy",
      hierarchyPts,
      4,
      hierarchyOk ? "Starts at H2, no skips" : "Check heading levels"
    ),
    mk("imageAlts", "Descriptive Image Alt Text", imageAltsPts, 4, `${validAlts}/${alts.length} valid`),
  ];

  const rawPoints = checks.reduce((sum, c) => sum + c.earned_points, 0);
  const score = Math.round((rawPoints / 106) * 100);
  const tier: ScoreTier = score >= 80 ? "strong" : score >= 56 ? "fair" : "weak";

  return {
    score,
    raw_points: rawPoints,
    max_raw_points: 106,
    tier,
    word_count: wordCount,
    checks,
  };
}

function computeLocalSlopLint(
  title: string,
  metaDescription: string,
  contentMarkdown: string
): SlopLintReport {
  const violations: SlopViolation[] = [];
  const proseOnly = contentMarkdown
    .replace(/```[\s\S]*?```/g, " ")
    .replace(/^>\s.*$/gm, " ");

  const checkZone = (zoneText: string, location: SlopLocation) => {
    const lower = zoneText.toLowerCase();
    for (const word of HARD_BANNED_WORDS) {
      const escaped = word.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
      const re = new RegExp(`\\b${escaped}(?:s|es|ed|ing|ly)?\\b`, "i");
      if (re.test(lower)) {
        violations.push({
          kind: "banned_word",
          location,
          matched_text: word,
          message: `Hard-banned AI-slop word "${word}" in ${location}`,
        });
      }
    }
    for (const phrase of HARD_BANNED_PHRASES) {
      if (lower.includes(phrase.toLowerCase())) {
        violations.push({
          kind: "banned_phrase",
          location,
          matched_text: phrase,
          message: `Hard-banned AI-slop phrase "${phrase}" in ${location}`,
        });
      }
    }
  };

  checkZone(title, "title");
  checkZone(metaDescription, "meta_description");
  checkZone(proseOnly, "body");

  const headings = [...proseOnly.matchAll(/^#{1,6}\s+(.+)$/gm)].map((m) => m[1]);
  for (const h of headings) {
    if (/\p{Extended_Pictographic}/u.test(h)) {
      violations.push({
        kind: "heading_emoji",
        location: "heading",
        matched_text: h,
        message: "Emoji inside Markdown heading is prohibited",
      });
    }
  }

  const titleEmDashes = (title.match(/—/g) ?? []).length;
  if (titleEmDashes > 0) {
    violations.push({
      kind: "em_dash_limit",
      location: "title",
      matched_text: "—",
      message: "Zero em-dashes allowed in title",
    });
  }
  const metaEmDashes = (metaDescription.match(/—/g) ?? []).length;
  if (metaEmDashes > 0) {
    violations.push({
      kind: "em_dash_limit",
      location: "meta_description",
      matched_text: "—",
      message: "Zero em-dashes allowed in meta description",
    });
  }
  const bodyEmDashes = (proseOnly.match(/—/g) ?? []).length;
  if (bodyEmDashes > 2) {
    violations.push({
      kind: "em_dash_limit",
      location: "body",
      matched_text: `— (${bodyEmDashes}x)`,
      message: `Article body exceeds max 2 em-dashes (found ${bodyEmDashes})`,
    });
  }

  if (
    /\bthis\s+(?:is\s+not|isn't)\s+[^.!?\n]+[.!?]\s*it(?:'s|\s+is)\s+/i.test(proseOnly) ||
    /\bthe\s+question\s+(?:isn't|is\s+not)\s+[^.!?\n]*[.,;]\s*it(?:'s|\s+is)\s+/i.test(proseOnly)
  ) {
    violations.push({
      kind: "binary_contrast",
      location: "body",
      matched_text: "This is not X. It's Y",
      message: "Formulaic binary-contrast sentence pattern detected",
    });
  }

  return {
    passed: violations.length === 0,
    violations,
  };
}

// =========================================================================
// Verbatim 7 pSEO Playbooks + Stateful In-Memory Mock Store (Vitest / Preview)
// =========================================================================

const BASE_PLAYBOOKS: Omit<PlaybookDto, "rendered_prompt">[] = [
  {
    id: "alternatives",
    title: "Alternatives",
    description:
      "Capture high-intent switchers searching for alternatives to leading competitors in your niche.",
    personalize_with_competitors: true,
  },
  {
    id: "vs_comparison",
    title: "Vs / Comparison",
    description:
      "Rank for head-to-head brand vs competitor and competitor vs competitor buyer matchups.",
    personalize_with_competitors: true,
  },
  {
    id: "best_of",
    title: "Best-of Listicles",
    description:
      "Target 'best [category]' and 'best [category] for [audience]' roundup keywords.",
    personalize_with_competitors: false,
  },
  {
    id: "use_case",
    title: "Use-case / Persona",
    description:
      "Match your product offering to specific buyer personas, industries, and jobs-to-be-done.",
    personalize_with_competitors: false,
  },
  {
    id: "integrations",
    title: "Integrations",
    description:
      "Target workflows connecting your product with adjacent tools in your customer stack.",
    personalize_with_competitors: false,
  },
  {
    id: "cost_pricing",
    title: "Cost & Pricing",
    description:
      "Capture bottom-of-funnel buyers researching category and competitor pricing before purchase.",
    personalize_with_competitors: false,
  },
  {
    id: "glossary",
    title: "Glossary / What is",
    description:
      "Build topical authority around low-competition definitional terms and core domain concepts.",
    personalize_with_competitors: false,
  },
];

const PLAYBOOK_TEMPLATES: Record<string, string> = {
  alternatives:
    "Plan a cluster of alternatives blog posts for my business. Identify the competitors or leading brands in my niche whose alternatives people actually search for, then research keywords like '[competitor] alternatives', 'best [competitor] alternatives' and 'free [competitor] alternative' with live search volume and difficulty. If my business is local, ecommerce or content rather than software, adapt the pattern to fit it (for example substitutes, dupes, or 'like [brand]'). Show me the alternative-post keywords we can realistically rank for, ranked by opportunity, so I can pick which ones to schedule as articles.",
  vs_comparison:
    "Plan a cluster of comparison blog posts for my business. Research '[my brand] vs [competitor]' keywords, plus high-value '[competitor] vs [competitor]' matchups in my niche where a neutral comparison article could rank, using live search volume and difficulty. Show me the strongest vs-post keywords ranked by how realistic they are for us to win, so I can pick which ones to schedule as articles.",
  best_of:
    "Plan a cluster of best-of listicle blog posts for my niche. Research 'best [category]', 'best [category] for [audience]' and 'top [category]' keywords where a roundup article featuring my business could rank, using live search volume and difficulty. Match [category] to what my business actually offers (a product, service, tool, place or resource). Prioritize long-tail variations with realistic difficulty and show me the strongest listicle keywords so I can pick which ones to schedule as articles.",
  use_case:
    "Plan a cluster of use-case and persona blog posts for my business. Break my audience into its main personas, industries and jobs-to-be-done, then research '[what I offer] for [persona or industry]' and '[use case] for [persona]' keywords with live search volume and difficulty. Show me the strongest use-case keywords grouped by persona so I can pick which ones to schedule as articles.",
  integrations:
    "Plan a cluster of integration blog posts for my product. List the tools and platforms my customers most likely use alongside my product, then research '[my product] [tool] integration', 'connect [tool] to [product category]' and '[tool] [category] integration' keywords with live search volume and difficulty. Show me the integration keywords with real demand and realistic difficulty so I can pick which ones to schedule as articles.",
  cost_pricing:
    "Plan a cluster of cost and pricing blog posts for my business. Research high-intent keywords like 'how much does [product or service] cost', '[category] pricing', 'average cost of [service]' and '[competitor] pricing' with live search volume and difficulty. These capture buyers comparing price and budget right before they decide. Match the phrasing to what my business sells. Show me the strongest cost and pricing keywords so I can pick which ones to schedule as articles.",
  glossary:
    "Plan a cluster of glossary blog posts for my niche. Collect the core terms, concepts and acronyms my audience needs explained, then research 'what is [term]', '[term] meaning' and '[term] definition' keywords with live search volume and difficulty. Prioritize definitional terms relevant to my business with low competition, and show me the strongest glossary keywords so I can pick which ones to schedule as articles.",
};

interface MockStore {
  machineSettings: MachineSettings;
  products: Product[];
  competitors: Competitor[];
  audiences: TargetAudience[];
  sources: KnowledgeSource[];
  facts: KnowledgeFact[];
  storedKeywords: KeywordRecord[];
  scheduledKeywords: ScheduledKeyword[];
  conversations: KeywordChatConversation[];
  messages: KeywordChatMessage[];
  linkTargets: LinkTarget[];
  articles: Article[];
  revisions: ArticleRevision[];
  gscConnections: GscConnection[];
  gscMetrics: GscPageMetric[];
  improvements: ImprovementTask[];
  citationQuestions: AiCitationQuestion[];
  citationRuns: AiCitationRun[];
  integrations: Integration[];
  providerHealth: ProviderHealth[];
  s3Secrets: Record<
    string,
    { access_key_id: string; secret_access_key: string }
  >;
  logoDataUrls: Record<string, string>;
}

function makeRichArticleMarkdown(): string {
  const filler =
    "Production GTM engineering pipelines benchmark API latency, deterministic field provenance, webhook idempotency keys, and verification confidence across millions of B2B records every week.";
  const block = (n: number) => Array.from({ length: n }, () => filler).join(" ");

  return [
    "## How a Contact Enrichment API Works in Production",
    "",
    "Teams building automated outbound and inbound routing use a contact enrichment api to resolve verified work emails, direct dials, and firmographic signals under sub-second SLAs. Compare [AcmeAPI Webhooks](https://acmeapi.example/docs/webhooks), [AcmeAPI Pricing](https://acmeapi.example/pricing), and [AcmeAPI Batch Endpoints](https://acmeapi.example/docs/batch), alongside protocol standards like [RFC 9110](https://www.rfc-editor.org/rfc/rfc9110) and [JSON Schema](https://json-schema.org/specification). " +
      block(8),
    "",
    "## Field Provenance and Waterfall Hit-Rate Economics",
    "",
    "| Tier | Credits per Lookup | Median Latency | Uptime SLA |",
    "| --- | --- | --- | --- |",
    "| Verified Email | 1 credit | 380ms | 99.95% |",
    "| Direct Phone | 3 credits | 620ms | 99.95% |",
    "",
    block(9),
    "",
    "### Schema Determinism for RevOps Warehouses",
    "",
    block(7),
    "",
    "## Webhook Idempotency and Retry Backoff Patterns",
    "",
    block(10),
    "",
    "## Evaluating Contact Enrichment API Providers",
    "",
    block(10),
    "",
    "## Production Rollout Checklist for GTM Engineers",
    "",
    block(10),
  ].join("\n");
}

function buildInitialMockStore(): MockStore {
  const nowDate = new Date();
  const now = nowDate.toISOString();
  const utcYear = nowDate.getUTCFullYear();
  const utcMonth = String(nowDate.getUTCMonth() + 1).padStart(2, "0");
  const currentMonthDate1 = `${utcYear}-${utcMonth}-18`;
  const currentMonthDate2 = `${utcYear}-${utcMonth}-12`;
  const richMd = makeRichArticleMarkdown();
  const richReq: LiveScoreRequest = {
    keyword: "contact enrichment api",
    title: "Contact Enrichment API: Architecture, Hit Rates, and Webhooks",
    slug: "contact-enrichment-api",
    meta_description:
      "Compare contact enrichment api endpoints, credit economics, webhook retry patterns, and 99.95% SLA benchmarks for modern B2B GTM stacks.",
    content_markdown: richMd,
    image_alt: "Contact Enrichment API cover diagram showing webhook waterfall",
    has_cover_image: true,
    site_domains: ["acmeapi.example", "northstar.example"],
    competitor_domains: ["apollo.io", "clearbit.com"],
    target_internal_links: 3,
    target_word_count_floor: 1500,
  };
  const richScore = computeLocalSeoScore(richReq);
  const richSlop = computeLocalSlopLint(
    richReq.title,
    richReq.meta_description,
    richMd
  );

  return {
    machineSettings: {
      singleton_id: 1,
      scheduler_enabled: true,
      max_concurrent_clis: 2,
      cli_paths_json: "{}",
      model_config_json: "{}",
      vault_mode: "file",
    },
    products: [
      {
        id: "prod-acmeapi",
        name: "AcmeAPI",
        website_url: "https://acmeapi.example",
        blog_path_prefixes_json: '["/blog/"]',
        language: "en",
        country: "US",
        description_md:
          "Real-time B2B contact & company enrichment API built for GTM engineers, RevOps pipelines, and AI sales agents.",
        brand_color: "#4a3fd6",
        tone_and_style: "Technical, direct, benchmark-driven",
        style_sample_articles_json: '["https://acmeapi.example/blog/webhook-enrichment"]',
        global_article_instructions:
          "Cite exact credit costs and latency SLAs from Business Knowledge. Prefer concrete JSON payload examples and GFM benchmark tables.",
        global_keyword_instructions:
          "Focus on developer-first enrichment API, waterfall data, and competitor alternatives.",
        auto_keywords_enabled: true,
        auto_publish_enabled: true,
        publish_days_json: '["Tue","Thu","Sat"]',
        publish_hour_utc: 8,
        internal_links_count: 3,
        only_prioritized_links: false,
        image_provider: "deterministic_svg",
        image_style: "sketch",
        featured_image_style: "signature",
        custom_image_preset_id: null,
        custom_featured_preset_id: null,
        toc_enabled: true,
        video_enabled: false,
        youtube_channel_url: null,
        cta_enabled: true,
        infographics_enabled: true,
        emojis_enabled: false,
        mention_similar_products: true,
        first_person_enabled: true,
        asset_store_config_json: JSON.stringify({
          endpoint_url: "https://abc123.r2.cloudflarestorage.com",
          bucket: "acmeapi-blog-assets",
          region: "auto",
          public_base_url: "https://assets.acmeapi.example/blog",
          key_prefix: "covers",
          secret_ref: "s3_prod-acmeapi",
        }),
        created_at: now,
        updated_at: now,
      },
      {
        id: "prod-northstar",
        name: "Northstar",
        website_url: "https://northstar.example",
        blog_path_prefixes_json: '["/blog/","/guides/"]',
        language: "en",
        country: "US",
        description_md:
          "Open-source GTM enrichment tables under AGPL-3.0 with sequential BYOK waterfalls, AI columns, and CRM sync.",
        brand_color: "#5646f5",
        design_md: "",
        design_tokens_json: "{}",
        tone_and_style: "Practical GTM playbook voice",
        style_sample_articles_json: "[]",
        global_article_instructions:
          "Include step-by-step enrichment table column setups, run-condition gates, and rate-limit guardrails.",
        global_keyword_instructions:
          "Focus on Clay and Bitscale alternatives, BYOK waterfall enrichment tables, and CRM sync.",
        auto_keywords_enabled: true,
        auto_publish_enabled: false,
        publish_days_json: '["Tue","Fri"]',
        publish_hour_utc: 7,
        internal_links_count: 3,
        only_prioritized_links: false,
        image_provider: "deterministic_svg",
        image_style: "sketch",
        featured_image_style: "blueprint",
        custom_image_preset_id: null,
        custom_featured_preset_id: null,
        toc_enabled: true,
        video_enabled: true,
        youtube_channel_url: "https://www.youtube.com/@Northstar",
        cta_enabled: true,
        infographics_enabled: true,
        emojis_enabled: false,
        mention_similar_products: true,
        first_person_enabled: false,
        asset_store_config_json: "{}",
        created_at: now,
        updated_at: now,
      },
    ],
    competitors: [
      {
        id: "comp-1",
        product_id: "prod-acmeapi",
        name: "Apollo",
        domain: "apollo.io",
        created_at: now,
        updated_at: now,
      },
      {
        id: "comp-2",
        product_id: "prod-acmeapi",
        name: "Clearbit",
        domain: "clearbit.com",
        created_at: now,
        updated_at: now,
      },
      {
        id: "comp-3",
        product_id: "prod-northstar",
        name: "PhantomBuster",
        domain: "phantombuster.com",
        created_at: now,
        updated_at: now,
      },
    ],
    audiences: [
      {
        id: "aud-1",
        product_id: "prod-acmeapi",
        persona_name: "GTM Engineers",
        description:
          "Technical growth engineers wiring enrichment webhooks into Clay, n8n, and custom Rust/TypeScript pipelines.",
        created_at: now,
        updated_at: now,
      },
      {
        id: "aud-2",
        product_id: "prod-northstar",
        persona_name: "Outbound Agencies",
        description:
          "Lead-gen operators running multi-client intent extraction and CRM enrichment workflows.",
        created_at: now,
        updated_at: now,
      },
    ],
    sources: [
      {
        id: "src-1",
        product_id: "prod-acmeapi",
        source_type: "website",
        title: "AcmeAPI Homepage & Pricing",
        url_or_path: "https://acmeapi.example/pricing",
        raw_text: "Verified email lookup costs 1 credit. 99.95% uptime SLA.",
        content_hash: "sha256:81af2c",
        status: "ready",
        error_message: null,
        last_read_at: now,
        created_at: now,
        updated_at: now,
      },
      {
        id: "src-2",
        product_id: "prod-acmeapi",
        source_type: "link",
        title: "AcmeAPI Webhook Docs",
        url_or_path: "https://acmeapi.example/docs/webhooks",
        raw_text: "HMAC-SHA256 webhook signatures with 1s, 2s, 4s retry backoff.",
        content_hash: "sha256:94bd11",
        status: "ready",
        error_message: null,
        last_read_at: now,
        created_at: now,
        updated_at: now,
      },
    ],
    facts: [
      {
        id: "fact-1",
        product_id: "prod-acmeapi",
        source_id: "src-1",
        category: "offer_prices",
        claim_text: "Verified B2B email enrichment costs 1 credit per resolved contact (zero credits charged on misses).",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "fact-2",
        product_id: "prod-acmeapi",
        source_id: "src-1",
        category: "credentials_proof",
        claim_text: "AcmeAPI maintains a 99.95% production uptime SLA with 380ms median lookup latency.",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "fact-3",
        product_id: "prod-acmeapi",
        source_id: "src-2",
        category: "how_we_work",
        claim_text: "Async batch webhooks sign every delivery with HMAC-SHA256 and idempotency keys.",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "fact-4",
        product_id: "prod-acmeapi",
        source_id: "src-1",
        category: "products_services",
        claim_text: "REST and batch endpoints enrich work email, direct phone, LinkedIn profile, and tech stack.",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "fact-5",
        product_id: "prod-acmeapi",
        source_id: "src-1",
        category: "policies_terms",
        claim_text: "Unused monthly credits roll over for 90 days on all self-serve tiers.",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "fact-6",
        product_id: "prod-northstar",
        source_id: null,
        category: "products_services",
        claim_text: "Northstar Cloud runs scheduled LinkedIn & web intent automations with built-in proxy rotation.",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
    ],
    storedKeywords: [
      {
        id: "kw-store-1",
        product_id: "prod-acmeapi",
        keyword: "clearbit alternatives for developers",
        search_volume: 720,
        demand_tier: "medium",
        difficulty: 31,
        opportunity_score: 84,
        volume_source: "autocomplete_serp",
        article_type: "list",
        article_subtype: "roundup",
        target_length: "long",
        quality_questions_json: JSON.stringify([
          "How did HubSpot bundling change Clearbit standalone API access?",
        ]),
        generation_source: "playbook",
        generation_context: "Alternatives Playbook",
        created_at: now,
        updated_at: now,
      },
      {
        id: "kw-store-2",
        product_id: "prod-acmeapi",
        keyword: "b2b company enrichment webhook",
        search_volume: 390,
        demand_tier: "long_tail",
        difficulty: 22,
        opportunity_score: 89,
        volume_source: "gsc",
        article_type: "guide",
        article_subtype: "how_to",
        target_length: "medium",
        quality_questions_json: JSON.stringify([
          "What payload fields are returned synchronously vs via webhook callback?",
        ]),
        generation_source: "gsc",
        generation_context: "GSC Query Discovery",
        created_at: now,
        updated_at: now,
      },
    ],
    scheduledKeywords: [
      {
        id: "sched-1",
        product_id: "prod-acmeapi",
        keyword: "apollo api alternatives",
        search_volume: 1100,
        demand_tier: "high",
        difficulty: 36,
        opportunity_score: 86,
        volume_source: "autocomplete_serp",
        article_type: "list",
        article_subtype: "roundup",
        target_length: "long",
        quality_questions_json: JSON.stringify([
          "What rate limits apply on AcmeAPI vs Apollo REST endpoints?",
          "Which migration steps matter most for GTM engineers?",
        ]),
        generation_source: "playbook",
        generation_context: "Alternatives Playbook",
        utc_scheduled_date: currentMonthDate1,
        slot_index: 0,
        quality_answers_json: JSON.stringify({
          "0": "AcmeAPI supports 250 req/sec burst with zero per-seat lock-in.",
        }),
        status: "scheduled",
        article_id: null,
        error_message: null,
        created_at: now,
        updated_at: now,
      },
      {
        id: "sched-2",
        product_id: "prod-acmeapi",
        keyword: "contact enrichment api",
        search_volume: 1600,
        demand_tier: "high",
        difficulty: 42,
        opportunity_score: 82,
        volume_source: "gsc",
        article_type: "guide",
        article_subtype: "explainer",
        target_length: "comprehensive",
        quality_questions_json: "[]",
        generation_source: "chat",
        generation_context: "Keyword Chat",
        utc_scheduled_date: currentMonthDate2,
        slot_index: 0,
        quality_answers_json: "{}",
        status: "completed",
        article_id: "art-1",
        error_message: null,
        created_at: now,
        updated_at: now,
      },
    ],
    conversations: [],
    messages: [],
    linkTargets: [
      {
        id: "lnk-1",
        product_id: "prod-acmeapi",
        url: "https://acmeapi.example/docs/webhooks",
        title: "Webhook Enrichment Guide",
        anchor_texts_json: '["AcmeAPI Webhooks","async enrichment webhooks"]',
        is_prioritized: true,
        is_manual: false,
        source_domain: "acmeapi.example",
        last_seen_at: now,
        created_at: now,
        updated_at: now,
      },
      {
        id: "lnk-2",
        product_id: "prod-acmeapi",
        url: "https://acmeapi.example/pricing",
        title: "AcmeAPI Credit Pricing",
        anchor_texts_json: '["AcmeAPI Pricing","pay-per-match credit pricing"]',
        is_prioritized: true,
        is_manual: false,
        source_domain: "acmeapi.example",
        last_seen_at: now,
        created_at: now,
        updated_at: now,
      },
      {
        id: "lnk-3",
        product_id: "prod-acmeapi",
        url: "https://northstar.example/guides/intent-signals",
        title: "Northstar Intent Signals Playbook",
        anchor_texts_json: '["B2B intent extraction workflows"]',
        is_prioritized: false,
        is_manual: true,
        source_domain: "northstar.example",
        last_seen_at: now,
        created_at: now,
        updated_at: now,
      },
    ],
    articles: [
      {
        id: "art-1",
        product_id: "prod-acmeapi",
        scheduled_keyword_id: "sched-2",
        keyword: "contact enrichment api",
        title: richReq.title,
        slug: richReq.slug,
        meta_description: richReq.meta_description,
        content_markdown: richMd,
        content_html:
          "<h2>How a Contact Enrichment API Works in Production</h2><p>Teams building automated outbound and inbound routing use a contact enrichment api...</p>",
        image_url: "https://assets.acmeapi.example/blog/contact-enrichment-api-signature-cover.webp",
        image_local_path: null,
        image_alt: richReq.image_alt ?? "",
        tags_json: '["contact enrichment","api","gtm"]',
        seo_score: richScore.score,
        seo_breakdown_json: JSON.stringify(richScore),
        fact_audit_json: JSON.stringify({
          passed: true,
          violations: [],
        } satisfies FactAuditReport),
        slop_lint_json: JSON.stringify(richSlop),
        word_count: richScore.word_count,
        status: "published",
        published_at: now,
        publish_error: null,
        created_at: now,
        updated_at: now,
      },
    ],
    revisions: [],
    gscConnections: [
      {
        id: "gsc-1",
        product_id: "prod-acmeapi",
        property_url: "sc-domain:acmeapi.example",
        auth_mode: "service_account",
        account_email: "outwriter-gsc@acmeapi-seo.iam.gserviceaccount.com",
        secret_ref: "gsc_prod-acmeapi",
        last_synced_at: now,
        last_error: null,
        created_at: now,
        updated_at: now,
      },
    ],
    gscMetrics: [
      {
        product_id: "prod-acmeapi",
        page_url: "https://acmeapi.example/blog/contact-enrichment-api",
        clicks: 412,
        impressions: 9840,
        ctr: 0.0418,
        avg_position: 5.4,
        top_queries_json: JSON.stringify([
          { query: "contact enrichment api", clicks: 210, impressions: 4300, position: 4.8 },
        ]),
        synced_at: now,
      },
      {
        product_id: "prod-acmeapi",
        page_url: "https://acmeapi.example/blog/waterfall-data-enrichment",
        clicks: 148,
        impressions: 7620,
        ctr: 0.0194,
        avg_position: 8.7,
        top_queries_json: JSON.stringify([
          { query: "waterfall data enrichment", clicks: 94, impressions: 5100, position: 8.2 },
        ]),
        synced_at: now,
      },
    ],
    improvements: [
      {
        id: "imp-1",
        product_id: "prod-acmeapi",
        article_id: null,
        page_url: "https://acmeapi.example/blog/waterfall-data-enrichment",
        slug: "waterfall-data-enrichment",
        opportunity_type: "striking_distance",
        projected_clicks: 240,
        baseline_markdown:
          "## What Is Waterfall Data Enrichment?\n\nLegacy enrichment tools query a single static database and miss 40% of technical buyers.\n\n## Sequential Provider Routing\n\nRouting lookups sequentially improves match rates.",
        rewrite_brief_json: JSON.stringify({
          target_keyword: "waterfall data enrichment",
          secondary_queries: ["waterfall enrichment api", "b2b enrichment hit rate"],
          diagnosis:
            "Ranking at position 8.7 with 7,620 impressions; missing latency/cost benchmark table and HMAC webhook pattern.",
          recommended_title:
            "Waterfall Data Enrichment: Hit-Rate Benchmarks & API Architecture",
          recommended_meta_description:
            "See how waterfall data enrichment raises B2B email match rates above 84% without paying double credits, with live API latency benchmarks.",
          sections_to_add_or_expand: [
            "Add GFM provider hit-rate & credit cost comparison table",
            "Document idempotency keys for async webhook waterfalls",
          ],
          sections_to_tighten_or_remove: ["Trim generic intro definition"],
          fact_grounding_notes: [
            "1 credit per resolved contact (zero credits on misses)",
            "99.95% uptime SLA with 380ms median latency",
          ],
          cta_and_internal_link_plan:
            "Link to https://acmeapi.example/docs/webhooks and https://acmeapi.example/pricing",
        } satisfies RewriteBrief),
        rewritten_title:
          "Waterfall Data Enrichment: Hit-Rate Benchmarks & API Architecture",
        rewritten_meta:
          "See how waterfall data enrichment raises B2B email match rates above 84% without paying double credits, with live API latency benchmarks.",
        rewritten_markdown:
          "## What Is Waterfall Data Enrichment?\n\nSingle-source B2B databases miss 35-45% of engineering and global GTM contacts. Waterfall data enrichment chains verification providers sequentially and charges 1 credit only when a verified email resolves.\n\n## Hit-Rate & Latency Benchmarks\n\n| Stage | Cumulative Hit Rate | Median Latency |\n| --- | --- | --- |\n| Primary API | 64% | 380ms |\n| Full Waterfall | 86% | 790ms |\n\n## Sequential Provider Routing with Webhooks\n\nUse HMAC-SHA256 signed callbacks from [AcmeAPI Webhooks](https://acmeapi.example/docs/webhooks) and review [AcmeAPI Pricing](https://acmeapi.example/pricing).",
        status: "awaiting_review",
        scheduled_for: null,
        created_at: now,
        updated_at: now,
      },
    ],
    citationQuestions: [
      {
        id: "cit-q1",
        product_id: "prod-acmeapi",
        question:
          "What are the best B2B contact enrichment APIs for GTM engineering pipelines?",
        persona: "GTM Engineers",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "cit-q2",
        product_id: "prod-acmeapi",
        question:
          "Which developer-friendly alternatives to Clearbit offer pay-per-match credit pricing?",
        persona: "RevOps Architects",
        enabled: true,
        created_at: now,
        updated_at: now,
      },
    ],
    citationRuns: [
      {
        id: "run-1",
        question_id: "cit-q1",
        product_id: "prod-acmeapi",
        engine: "claude",
        named_product: true,
        competitors_named_json: '["Apollo","Clearbit"]',
        cited_urls_json:
          '["https://acmeapi.example/docs/webhooks","https://g2.com/categories/data-enrichment"]',
        answer_text: "AcmeAPI, Apollo, and Clearbit lead developer enrichment workflows.",
        checked_at: now,
      },
      {
        id: "run-2",
        question_id: "cit-q1",
        product_id: "prod-acmeapi",
        engine: "codex",
        named_product: true,
        competitors_named_json: '["Apollo"]',
        cited_urls_json:
          '["https://g2.com/categories/data-enrichment","https://clay.com/blog/enrichment-apis"]',
        answer_text: "AcmeAPI and Apollo provide webhook-backed B2B enrichment endpoints.",
        checked_at: now,
      },
      {
        id: "run-3",
        question_id: "cit-q1",
        product_id: "prod-acmeapi",
        engine: "gemini",
        named_product: false,
        competitors_named_json: '["Apollo","Clearbit"]',
        cited_urls_json: '["https://clay.com/blog/enrichment-apis"]',
        answer_text: "Apollo and Clearbit are widely used enrichment providers.",
        checked_at: now,
      },
    ],
    integrations: [
      {
        id: "int-1",
        product_id: "prod-acmeapi",
        name: "acmeapi-website Production Webhook",
        kind: "outrank_webhook",
        config_json: JSON.stringify({
          endpoint_url: "https://acmeapi.example/api/outrank",
        }),
        secret_ref: "integration_int-1",
        handles_updates: true,
        is_default: true,
        created_at: now,
        updated_at: now,
      },
      {
        id: "int-2",
        product_id: "prod-acmeapi",
        name: "Local Git Content Backup",
        kind: "local_markdown",
        config_json: JSON.stringify({
          output_dir: "./content/blog",
          write_html: false,
          images_subdir: "images",
        }),
        secret_ref: null,
        handles_updates: true,
        is_default: false,
        created_at: now,
        updated_at: now,
      },
    ],
    providerHealth: [
      {
        provider: "claude",
        available: true,
        ready: true,
        binary_path: "/opt/homebrew/bin/claude",
        version: "claude 1.0.24 (Ultra signed-in)",
        error: null,
      },
      {
        provider: "codex",
        available: true,
        ready: true,
        binary_path: "/opt/homebrew/bin/codex",
        version: "codex 0.19.2 (Ultra signed-in)",
        error: null,
      },
      {
        provider: "gemini",
        available: true,
        ready: true,
        binary_path: "/opt/homebrew/bin/gemini",
        version: "gemini 0.4.1 (Google Ultra signed-in)",
        error: null,
      },
    ],
    s3Secrets: {
      "s3_prod-acmeapi": {
        access_key_id: "AKIA_INITIAL_MOCK",
        secret_access_key: "SECRET_INITIAL_MOCK",
      },
    },
    logoDataUrls: {},
  };
}

let mockStore: MockStore = buildInitialMockStore();
let mockIdSeq = 100;

function nextMockId(prefix: string): string {
  mockIdSeq += 1;
  return `${prefix}-${mockIdSeq}`;
}

export function resetMockDesktopStore(): void {
  mockStore = buildInitialMockStore();
  mockIdSeq = 100;
}

function buildMockCitationMatrix(productId: string): CitationSummaryMatrix {
  const questions = mockStore.citationQuestions.filter(
    (q) => q.product_id === productId
  );
  const runs = mockStore.citationRuns.filter((r) => r.product_id === productId);

  const latestFor = (qid: string, engine: CitationEngine): EngineRunCell | null => {
    const matching = runs.filter(
      (r) => r.question_id === qid && r.engine === engine
    );
    const last = matching[matching.length - 1];
    if (!last) return null;
    return {
      run_id: last.id,
      engine: last.engine,
      named_product: last.named_product,
      competitors_named: JSON.parse(last.competitors_named_json || "[]") as string[],
      cited_urls: JSON.parse(last.cited_urls_json || "[]") as string[],
      checked_at: last.checked_at,
    };
  };

  const rows: QuestionCitationRow[] = questions.map((q) => ({
    question_id: q.id,
    question: q.question,
    persona: q.persona,
    enabled: q.enabled,
    claude: latestFor(q.id, "claude"),
    codex: latestFor(q.id, "codex"),
    gemini: latestFor(q.id, "gemini"),
  }));

  const engines: CitationEngine[] = ["claude", "codex", "gemini"];
  const per_engine: EngineShareSummary[] = engines.map((eng) => {
    const engRuns = rows
      .map((r) => r[eng])
      .filter((cell): cell is EngineRunCell => cell !== null);
    const mentions = engRuns.filter((c) => c.named_product).length;
    return {
      engine: eng,
      total_runs: engRuns.length,
      mentions_count: mentions,
      mention_rate: engRuns.length > 0 ? mentions / engRuns.length : 0,
    };
  });

  const urlMap = new Map<string, CitedListicleEntry>();
  for (const r of runs) {
    const urls = JSON.parse(r.cited_urls_json || "[]") as string[];
    for (const u of urls) {
      let domain = "external";
      try {
        domain = new URL(u).hostname.replace(/^www\./, "");
      } catch {
        // ignore
      }
      if (domain.includes("acmeapi.example") || domain.includes("northstar.example")) continue;
      const existing = urlMap.get(u);
      if (existing) {
        existing.citation_count += 1;
        if (!existing.engines.includes(r.engine)) {
          existing.engines.push(r.engine);
        }
        if (r.named_product) existing.product_mentioned_in_same_run = true;
      } else {
        urlMap.set(u, {
          url: u,
          domain,
          engines: [r.engine],
          citation_count: 1,
          product_mentioned_in_same_run: r.named_product,
        });
      }
    }
  }

  return {
    product_id: productId,
    total_questions: questions.length,
    rows,
    per_engine,
    cited_listicles: [...urlMap.values()].sort(
      (a, b) => b.citation_count - a.citation_count
    ),
  };
}

// =========================================================================
// Typed Desktop IPC Client (Tauri v2 invoke + Stateful Fallback)
// =========================================================================

export const ipc = {
  async listProducts(): Promise<Product[]> {
    if (isTauriRuntime()) return invoke<Product[]>("list_products");
    return [...mockStore.products];
  },

  async upsertProduct(product: Product): Promise<Product> {
    if (isTauriRuntime()) return invoke<Product>("upsert_product", { product });
    const now = new Date().toISOString();
    const id = product.id.trim() || nextMockId("prod");
    const saved: Product = {
      ...product,
      id,
      created_at: product.created_at || now,
      updated_at: now,
    };
    const idx = mockStore.products.findIndex((p) => p.id === id);
    if (idx >= 0) mockStore.products[idx] = saved;
    else mockStore.products.push(saved);
    return saved;
  },

  async deleteProduct(productId: string): Promise<void> {
    if (isTauriRuntime()) return invoke<void>("delete_product", { productId });
    mockStore.products = mockStore.products.filter((p) => p.id !== productId);
  },

  async exportProductBundle(
    productId: string,
    outputPath?: string | null
  ): Promise<WorkspaceBundle> {
    if (isTauriRuntime()) {
      return invoke<WorkspaceBundle>("export_product_bundle", {
        productId,
        outputPath: outputPath ?? null,
      });
    }
    const product =
      mockStore.products.find((p) => p.id === productId) ?? mockStore.products[0];
    return {
      schema_version: 1,
      exported_at: new Date().toISOString(),
      product,
      competitors: mockStore.competitors.filter((c) => c.product_id === productId),
      target_audiences: mockStore.audiences.filter((a) => a.product_id === productId),
      knowledge_sources: mockStore.sources.filter((s) => s.product_id === productId),
      knowledge_facts: mockStore.facts.filter((f) => f.product_id === productId),
      keywords_storage: mockStore.storedKeywords.filter(
        (k) => k.product_id === productId
      ),
      scheduled_keywords: mockStore.scheduledKeywords.filter(
        (k) => k.product_id === productId
      ),
      link_targets: mockStore.linkTargets.filter((l) => l.product_id === productId),
      image_presets: [],
      articles: mockStore.articles.filter((a) => a.product_id === productId),
      integrations: mockStore.integrations.filter((i) => i.product_id === productId),
      ai_citation_questions: mockStore.citationQuestions.filter(
        (q) => q.product_id === productId
      ),
    };
  },

  async importProductBundle(
    bundle?: WorkspaceBundle | null,
    filePath?: string | null
  ): Promise<MergeStats> {
    if (isTauriRuntime()) {
      return invoke<MergeStats>("import_product_bundle", {
        bundle: bundle ?? null,
        filePath: filePath ?? null,
      });
    }
    if (bundle?.product) {
      await this.upsertProduct(bundle.product);
      let inserted = 1;
      for (const comp of bundle.competitors ?? []) {
        await this.upsertCompetitor(comp);
        inserted += 1;
      }
      for (const aud of bundle.target_audiences ?? []) {
        await this.upsertTargetAudience(aud);
        inserted += 1;
      }
      for (const lnk of bundle.link_targets ?? []) {
        const existsIdx = mockStore.linkTargets.findIndex((l) => l.id === lnk.id);
        if (existsIdx >= 0) mockStore.linkTargets[existsIdx] = lnk;
        else {
          mockStore.linkTargets.push(lnk);
          inserted += 1;
        }
      }
      return { inserted, updated: 0, skipped_older: 0 };
    }
    return { inserted: 0, updated: 1, skipped_older: 0 };
  },

  async getProviderHealth(
    probeReadiness = false,
    timeoutMs?: number
  ): Promise<ProviderHealth[]> {
    if (isTauriRuntime()) {
      return invoke<ProviderHealth[]>("get_provider_health", {
        probeReadiness,
        timeoutMs: timeoutMs ?? null,
      });
    }
    return [...mockStore.providerHealth];
  },

  async getMachineSettings(): Promise<MachineSettings> {
    if (isTauriRuntime()) return invoke<MachineSettings>("get_machine_settings");
    return { ...mockStore.machineSettings };
  },

  async updateMachineSettings(settings: MachineSettings): Promise<MachineSettings> {
    if (isTauriRuntime()) {
      return invoke<MachineSettings>("update_machine_settings", { settings });
    }
    mockStore.machineSettings = { ...settings };
    return { ...mockStore.machineSettings };
  },

  async discoverLocalModels(baseUrl: string): Promise<string[]> {
    if (isTauriRuntime()) {
      return invoke<string[]>("discover_local_models", { baseUrl });
    }
    void baseUrl;
    return ["qwen2.5:32b", "llama3.3:70b", "gemma3:27b"];
  },

  async checkForAppUpdate(): Promise<AppUpdateInfo> {
    if (isTauriRuntime()) {
      return invoke<AppUpdateInfo>("check_for_app_update");
    }
    return {
      available: false,
      current_version: "0.1.0",
      version: null,
      body: null,
      pub_date: null,
    };
  },

  async installAppUpdate(): Promise<boolean> {
    if (isTauriRuntime()) {
      return invoke<boolean>("install_app_update");
    }
    return false;
  },

  async listCompetitors(productId: string): Promise<Competitor[]> {
    if (isTauriRuntime()) {
      return invoke<Competitor[]>("list_competitors", { productId });
    }
    return mockStore.competitors.filter((c) => c.product_id === productId);
  },

  async upsertCompetitor(competitor: Competitor): Promise<Competitor> {
    if (isTauriRuntime()) {
      return invoke<Competitor>("upsert_competitor", { competitor });
    }
    const now = new Date().toISOString();
    const id = competitor.id.trim() || nextMockId("comp");
    const saved: Competitor = {
      ...competitor,
      id,
      created_at: competitor.created_at || now,
      updated_at: now,
    };
    const idx = mockStore.competitors.findIndex((c) => c.id === id);
    if (idx >= 0) mockStore.competitors[idx] = saved;
    else mockStore.competitors.push(saved);
    return saved;
  },

  async deleteCompetitor(competitorId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_competitor", { competitorId });
    }
    mockStore.competitors = mockStore.competitors.filter(
      (c) => c.id !== competitorId
    );
  },

  async listTargetAudiences(productId: string): Promise<TargetAudience[]> {
    if (isTauriRuntime()) {
      return invoke<TargetAudience[]>("list_target_audiences", { productId });
    }
    return mockStore.audiences.filter((a) => a.product_id === productId);
  },

  async upsertTargetAudience(audience: TargetAudience): Promise<TargetAudience> {
    if (isTauriRuntime()) {
      return invoke<TargetAudience>("upsert_target_audience", { audience });
    }
    const now = new Date().toISOString();
    const id = audience.id.trim() || nextMockId("aud");
    const saved: TargetAudience = {
      ...audience,
      id,
      created_at: audience.created_at || now,
      updated_at: now,
    };
    const idx = mockStore.audiences.findIndex((a) => a.id === id);
    if (idx >= 0) mockStore.audiences[idx] = saved;
    else mockStore.audiences.push(saved);
    return saved;
  },

  async deleteTargetAudience(audienceId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_target_audience", { audienceId });
    }
    mockStore.audiences = mockStore.audiences.filter((a) => a.id !== audienceId);
  },

  async listKnowledgeSources(productId: string): Promise<KnowledgeSource[]> {
    if (isTauriRuntime()) {
      return invoke<KnowledgeSource[]>("list_knowledge_sources", { productId });
    }
    return mockStore.sources.filter((s) => s.product_id === productId);
  },

  async deleteKnowledgeSource(sourceId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_knowledge_source", { sourceId });
    }
    mockStore.sources = mockStore.sources.filter((s) => s.id !== sourceId);
  },

  async listFacts(
    productId: string,
    category?: FactCategory | null,
    enabledOnly = false,
    searchQuery?: string | null
  ): Promise<KnowledgeFact[]> {
    if (isTauriRuntime()) {
      return invoke<KnowledgeFact[]>("list_facts", {
        productId,
        category: category ?? null,
        enabledOnly,
        searchQuery: searchQuery ?? null,
      });
    }
    const q = (searchQuery ?? "").trim().toLowerCase();
    return mockStore.facts.filter((f) => {
      if (f.product_id !== productId) return false;
      if (category && f.category !== category) return false;
      if (enabledOnly && !f.enabled) return false;
      if (q && !f.claim_text.toLowerCase().includes(q)) return false;
      return true;
    });
  },

  async upsertFact(input: UpsertFactInput): Promise<KnowledgeFact> {
    if (isTauriRuntime()) {
      return invoke<KnowledgeFact>("upsert_fact", { input });
    }
    const now = new Date().toISOString();
    const id = input.id?.trim() || nextMockId("fact");
    const existing = mockStore.facts.find((f) => f.id === id);
    const saved: KnowledgeFact = {
      id,
      product_id: input.product_id,
      source_id: existing?.source_id ?? null,
      category: input.category,
      claim_text: input.claim_text,
      enabled: input.enabled ?? true,
      created_at: existing?.created_at ?? now,
      updated_at: now,
    };
    const idx = mockStore.facts.findIndex((f) => f.id === id);
    if (idx >= 0) mockStore.facts[idx] = saved;
    else mockStore.facts.unshift(saved);
    return saved;
  },

  async toggleFact(factId: string, enabled: boolean): Promise<KnowledgeFact> {
    if (isTauriRuntime()) {
      return invoke<KnowledgeFact>("toggle_fact", { factId, enabled });
    }
    const idx = mockStore.facts.findIndex((f) => f.id === factId);
    if (idx < 0) throw new Error(`Fact not found: ${factId}`);
    mockStore.facts[idx] = {
      ...mockStore.facts[idx],
      enabled,
      updated_at: new Date().toISOString(),
    };
    return mockStore.facts[idx];
  },

  async deleteFact(factId: string): Promise<void> {
    if (isTauriRuntime()) return invoke<void>("delete_fact", { factId });
    mockStore.facts = mockStore.facts.filter((f) => f.id !== factId);
  },

  async ingestKnowledgeSource(input: IngestSourceInput): Promise<IngestSummary> {
    if (isTauriRuntime()) {
      return invoke<IngestSummary>("ingest_knowledge_source", { input });
    }
    const now = new Date().toISOString();
    const src: KnowledgeSource = {
      id: input.id ?? nextMockId("src"),
      product_id: input.product_id,
      source_type: input.source_type,
      title: input.title || input.url_or_path || "Knowledge Note",
      url_or_path: input.url_or_path ?? "",
      raw_text: input.raw_text ?? "",
      content_hash: `sha256:${Date.now().toString(16)}`,
      status: "ready",
      error_message: null,
      last_read_at: now,
      created_at: now,
      updated_at: now,
    };
    mockStore.sources.unshift(src);
    let added = 0;
    if (input.raw_text?.trim()) {
      mockStore.facts.unshift({
        id: nextMockId("fact"),
        product_id: input.product_id,
        source_id: src.id,
        category: "products_services",
        claim_text: input.raw_text.trim().slice(0, 220),
        enabled: true,
        created_at: now,
        updated_at: now,
      });
      added = 1;
    }
    return {
      source: src,
      skipped_unchanged: false,
      facts_added: added,
      facts_superseded: 0,
      facts_deduplicated: 0,
    };
  },

  async rereadWebsite(productId: string, force = false): Promise<RereadSummary> {
    if (isTauriRuntime()) {
      return invoke<RereadSummary>("reread_website", { productId, force });
    }
    return {
      pages_discovered: 6,
      pages_ingested: force ? 6 : 2,
      pages_skipped_unchanged: force ? 0 : 4,
      facts_added: 2,
      facts_superseded: 0,
    };
  },

  async listCalendar(
    productId: string,
    startDate?: string | null,
    endDate?: string | null
  ): Promise<ScheduledKeyword[]> {
    if (isTauriRuntime()) {
      return invoke<ScheduledKeyword[]>("list_calendar", {
        productId,
        startDate: startDate ?? null,
        endDate: endDate ?? null,
      });
    }
    return mockStore.scheduledKeywords.filter((sk) => {
      if (sk.product_id !== productId) return false;
      if (startDate && sk.utc_scheduled_date < startDate) return false;
      if (endDate && sk.utc_scheduled_date > endDate) return false;
      return true;
    });
  },

  async listStoredKeywords(productId: string): Promise<KeywordRecord[]> {
    if (isTauriRuntime()) {
      return invoke<KeywordRecord[]>("list_stored_keywords", { productId });
    }
    return mockStore.storedKeywords.filter((k) => k.product_id === productId);
  },

  async scheduleKeywords(
    productId: string,
    items: ScheduleKeywordInput[]
  ): Promise<ScheduleBatchResult> {
    if (isTauriRuntime()) {
      return invoke<ScheduleBatchResult>("schedule_keywords", {
        productId,
        items,
      });
    }
    const now = new Date().toISOString();
    const scheduled: ScheduledKeyword[] = [];
    const skipped: string[] = [];

    for (const item of items) {
      const sameDay = mockStore.scheduledKeywords.filter(
        (s) =>
          s.product_id === productId &&
          s.utc_scheduled_date === item.utc_scheduled_date
      );
      if (sameDay.length >= 3) {
        skipped.push(item.keyword);
        continue;
      }
      const usedSlots = new Set(sameDay.map((s) => s.slot_index));
      const slot = [0, 1, 2].find((idx) => !usedSlots.has(idx)) ?? 0;
      const sk: ScheduledKeyword = {
        id: nextMockId("sched"),
        product_id: productId,
        keyword: item.keyword,
        search_volume: item.search_volume,
        demand_tier: item.demand_tier,
        difficulty: item.difficulty,
        opportunity_score: item.opportunity_score,
        volume_source: item.volume_source,
        article_type: item.article_type,
        article_subtype: item.article_subtype,
        target_length: item.target_length,
        quality_questions_json: JSON.stringify(item.quality_questions ?? []),
        generation_source: item.generation_source,
        generation_context: item.generation_context,
        utc_scheduled_date: item.utc_scheduled_date,
        slot_index: slot,
        quality_answers_json: "{}",
        status: "scheduled",
        article_id: null,
        error_message: null,
        created_at: now,
        updated_at: now,
      };
      mockStore.scheduledKeywords.push(sk);
      if (item.stored_keyword_id) {
        mockStore.storedKeywords = mockStore.storedKeywords.filter(
          (k) => k.id !== item.stored_keyword_id
        );
      }
      scheduled.push(sk);
    }

    return {
      scheduled,
      skipped_count: skipped.length,
      skipped_keywords: skipped,
    };
  },

  async moveScheduledKeyword(
    scheduledKeywordId: string,
    utcScheduledDate: string
  ): Promise<ScheduledKeyword> {
    if (isTauriRuntime()) {
      return invoke<ScheduledKeyword>("move_scheduled_keyword", {
        scheduledKeywordId,
        utcScheduledDate,
      });
    }
    const cleanDate = utcScheduledDate.trim();
    if (!/^\d{4}-\d{2}-\d{2}$/.test(cleanDate)) {
      throw new Error(
        `invalid utc_scheduled_date \`${utcScheduledDate}\` (expected YYYY-MM-DD)`
      );
    }
    const idx = mockStore.scheduledKeywords.findIndex(
      (s) => s.id === scheduledKeywordId
    );
    if (idx < 0) {
      throw new Error(`Scheduled keyword not found: ${scheduledKeywordId}`);
    }
    const existing = mockStore.scheduledKeywords[idx];
    if (existing.utc_scheduled_date === cleanDate) {
      return { ...existing };
    }
    if (existing.status === "generating") {
      throw new Error(
        `cannot move keyword \`${existing.keyword}\` while generation is running`
      );
    }
    const sameDay = mockStore.scheduledKeywords.filter(
      (s) =>
        s.product_id === existing.product_id &&
        s.utc_scheduled_date === cleanDate &&
        s.id !== existing.id
    );
    if (sameDay.length >= 3) {
      throw new Error("day already has maximum 3 scheduled slots");
    }
    const usedSlots = new Set(sameDay.map((s) => s.slot_index));
    const slot = [0, 1, 2].find((s) => !usedSlots.has(s));
    if (slot === undefined) {
      throw new Error("day already has maximum 3 scheduled slots");
    }
    const updated: ScheduledKeyword = {
      ...existing,
      utc_scheduled_date: cleanDate,
      slot_index: slot,
      updated_at: new Date().toISOString(),
    };
    mockStore.scheduledKeywords[idx] = updated;
    return { ...updated };
  },

  async unscheduleKeyword(scheduledKeywordId: string): Promise<KeywordRecord> {
    if (isTauriRuntime()) {
      return invoke<KeywordRecord>("unschedule_keyword", { scheduledKeywordId });
    }
    const found = mockStore.scheduledKeywords.find(
      (s) => s.id === scheduledKeywordId
    );
    if (!found) throw new Error(`Scheduled keyword not found: ${scheduledKeywordId}`);
    mockStore.scheduledKeywords = mockStore.scheduledKeywords.filter(
      (s) => s.id !== scheduledKeywordId
    );
    const rec: KeywordRecord = {
      id: nextMockId("kw"),
      product_id: found.product_id,
      keyword: found.keyword,
      search_volume: found.search_volume,
      demand_tier: found.demand_tier,
      difficulty: found.difficulty,
      opportunity_score: found.opportunity_score,
      volume_source: found.volume_source,
      article_type: found.article_type,
      article_subtype: found.article_subtype,
      target_length: found.target_length,
      quality_questions_json: found.quality_questions_json,
      generation_source: found.generation_source,
      generation_context: found.generation_context,
      created_at: found.created_at,
      updated_at: new Date().toISOString(),
    };
    mockStore.storedKeywords.unshift(rec);
    return rec;
  },

  async updateScheduledKeywordAnswers(
    scheduledKeywordId: string,
    qualityAnswersJson: string
  ): Promise<ScheduledKeyword> {
    if (isTauriRuntime()) {
      return invoke<ScheduledKeyword>("update_scheduled_keyword_answers", {
        scheduledKeywordId,
        qualityAnswersJson,
      });
    }
    const idx = mockStore.scheduledKeywords.findIndex(
      (s) => s.id === scheduledKeywordId
    );
    if (idx < 0) throw new Error("Scheduled keyword not found");
    mockStore.scheduledKeywords[idx] = {
      ...mockStore.scheduledKeywords[idx],
      quality_answers_json: qualityAnswersJson,
      updated_at: new Date().toISOString(),
    };
    return mockStore.scheduledKeywords[idx];
  },

  async listPlaybooks(productId?: string | null): Promise<PlaybookDto[]> {
    if (isTauriRuntime()) {
      return invoke<PlaybookDto[]>("list_playbooks", {
        productId: productId ?? null,
      });
    }
    const comps = productId
      ? mockStore.competitors
          .filter((c) => c.product_id === productId)
          .map((c) => c.name)
      : [];
    return BASE_PLAYBOOKS.map((pb) => {
      const tpl = PLAYBOOK_TEMPLATES[pb.id];
      const rendered =
        pb.personalize_with_competitors && comps.length > 0
          ? `${tpl}\n\nKnown competitors in workspace: ${comps.join(", ")}.`
          : tpl;
      return {
        ...pb,
        rendered_prompt: rendered,
      };
    });
  },

  async listChatConversations(
    productId: string
  ): Promise<KeywordChatConversation[]> {
    if (isTauriRuntime()) {
      return invoke<KeywordChatConversation[]>("list_chat_conversations", {
        productId,
      });
    }
    return mockStore.conversations.filter((c) => c.product_id === productId);
  },

  async getChatMessages(conversationId: string): Promise<KeywordChatMessage[]> {
    if (isTauriRuntime()) {
      return invoke<KeywordChatMessage[]>("get_chat_messages", { conversationId });
    }
    return mockStore.messages.filter((m) => m.conversation_id === conversationId);
  },

  async sendKeywordChat(request: SendKeywordChatRequest): Promise<ChatTurnResult> {
    if (isTauriRuntime()) {
      return invoke<ChatTurnResult>("send_keyword_chat", { request });
    }
    const now = new Date().toISOString();
    const cid = request.conversation_id || nextMockId("conv");
    const existingConvIdx = mockStore.conversations.findIndex(
      (c) => c.id === cid
    );
    if (existingConvIdx < 0) {
      mockStore.conversations.unshift({
        id: cid,
        product_id: request.product_id,
        title: request.playbook_id
          ? `pSEO Playbook: ${request.playbook_id}`
          : request.user_message.slice(0, 48) || "Keyword Research",
        playbook_id: request.playbook_id ?? null,
        messages_json: "[]",
        created_at: now,
        updated_at: now,
      });
    } else {
      const updatedConv = {
        ...mockStore.conversations[existingConvIdx],
        updated_at: now,
      };
      mockStore.conversations.splice(existingConvIdx, 1);
      mockStore.conversations.unshift(updatedConv);
    }

    const userText =
      request.user_message.trim() ||
      (request.playbook_id ? PLAYBOOK_TEMPLATES[request.playbook_id] : "");
    mockStore.messages.push({
      id: nextMockId("msg"),
      conversation_id: cid,
      product_id: request.product_id,
      role: "user",
      content: userText,
      tool_payload_json: null,
      created_at: now,
      updated_at: now,
    });

    const discovered: KeywordRecord = {
      id: nextMockId("kw"),
      product_id: request.product_id,
      keyword: request.playbook_id
        ? `${request.playbook_id.replace("_", " ")} api comparison`
        : "realtime contact enrichment api",
      search_volume: 640,
      demand_tier: "medium",
      difficulty: 28,
      opportunity_score: 88,
      volume_source: "autocomplete_serp",
      article_type: "list",
      article_subtype: "comparison",
      target_length: "long",
      quality_questions_json: "[]",
      generation_source: request.playbook_id ? "playbook" : "chat",
      generation_context: request.playbook_id ?? "chat",
      created_at: now,
      updated_at: now,
    };
    mockStore.storedKeywords.unshift(discovered);

    const assistantMessage: KeywordChatMessage = {
      id: nextMockId("msg"),
      conversation_id: cid,
      product_id: request.product_id,
      role: "assistant",
      content: `Researched live SERP demand and added "${discovered.keyword}" (Difficulty ${discovered.difficulty}, Opportunity ${discovered.opportunity_score}) to Stored Keywords.`,
      tool_payload_json: null,
      created_at: now,
      updated_at: now,
    };
    mockStore.messages.push(assistantMessage);

    const turnResult: ChatTurnResult = {
      conversation_id: cid,
      assistant_message: assistantMessage,
      discovered_keywords: [discovered],
      scheduled_keywords: [],
      skipped_schedule_count: 0,
      unscheduled_keywords: [],
      improvements: [],
    };

    emitMockEvent("keyword-chat:event", {
      product_id: request.product_id,
      conversation_id: cid,
      event: { type: "done", data: turnResult },
    });

    return turnResult;
  },

  async syncLinkTargets(
    productId: string,
    includePortfolio = false,
    sitemapUrlOverride?: string | null
  ): Promise<SitemapSyncSummary> {
    if (isTauriRuntime()) {
      return invoke<SitemapSyncSummary>("sync_link_targets", {
        productId,
        includePortfolio,
        sitemapUrlOverride: sitemapUrlOverride ?? null,
      });
    }
    return {
      sitemaps_fetched: includePortfolio ? 2 : 1,
      urls_discovered: 18,
      targets_inserted: 2,
      targets_updated: 16,
    };
  },

  async listLinkTargets(productId: string): Promise<LinkTarget[]> {
    if (isTauriRuntime()) {
      return invoke<LinkTarget[]>("list_link_targets", { productId });
    }
    return mockStore.linkTargets.filter((l) => l.product_id === productId);
  },

  async upsertLinkTarget(input: ManualLinkTargetInput): Promise<LinkTarget> {
    if (isTauriRuntime()) {
      return invoke<LinkTarget>("upsert_link_target", { input });
    }
    const now = new Date().toISOString();
    let domain = "manual";
    try {
      domain = new URL(input.url).hostname;
    } catch {
      // ignore
    }
    const target: LinkTarget = {
      id: input.id ?? nextMockId("lnk"),
      product_id: input.product_id,
      url: input.url,
      title: input.title || input.url,
      anchor_texts_json: JSON.stringify(input.anchor_texts),
      is_prioritized: input.is_prioritized,
      is_manual: true,
      source_domain: domain,
      last_seen_at: now,
      created_at: now,
      updated_at: now,
    };
    mockStore.linkTargets.unshift(target);
    return target;
  },

  async toggleLinkTargetPriority(
    targetId: string,
    isPrioritized: boolean
  ): Promise<LinkTarget> {
    if (isTauriRuntime()) {
      return invoke<LinkTarget>("toggle_link_target_priority", {
        targetId,
        isPrioritized,
      });
    }
    const idx = mockStore.linkTargets.findIndex((l) => l.id === targetId);
    if (idx < 0) throw new Error("Link target not found");
    mockStore.linkTargets[idx] = {
      ...mockStore.linkTargets[idx],
      is_prioritized: isPrioritized,
      updated_at: new Date().toISOString(),
    };
    return mockStore.linkTargets[idx];
  },

  async deleteLinkTarget(targetId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_link_target", { targetId });
    }
    mockStore.linkTargets = mockStore.linkTargets.filter((l) => l.id !== targetId);
  },

  async generateArticleNow(scheduledKeywordId: string): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("generate_article_now", { scheduledKeywordId });
    }
    const skIdx = mockStore.scheduledKeywords.findIndex(
      (s) => s.id === scheduledKeywordId
    );
    if (skIdx < 0) throw new Error("Scheduled keyword not found");
    const sk = mockStore.scheduledKeywords[skIdx];
    emitMockEvent("pipeline:progress", {
      job_run_id: "job-mock-1",
      scheduled_keyword_id: scheduledKeywordId,
      stage_number: 5,
      stage: "seo_score_and_visuals",
      message: `Completed 5-stage draft & 14-check scorer for "${sk.keyword}"`,
    });
    const now = new Date().toISOString();
    const slug = sk.keyword
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/(^-|-$)/g, "");
    const md = makeRichArticleMarkdown().replace(
      /contact enrichment api/gi,
      sk.keyword
    );
    const title = `${sk.keyword.replace(/\b\w/g, (c) => c.toUpperCase())}: Benchmarks & Architecture`;
    const meta = `Technical comparison and production benchmarks for ${sk.keyword}, including credit economics, webhook retries, and latency SLAs.`;
    const score = computeLocalSeoScore({
      keyword: sk.keyword,
      title,
      slug,
      meta_description: meta,
      content_markdown: md,
      image_alt: `${title} featured cover diagram`,
      has_cover_image: true,
    });
    const art: Article = {
      id: nextMockId("art"),
      product_id: sk.product_id,
      scheduled_keyword_id: sk.id,
      keyword: sk.keyword,
      title,
      slug,
      meta_description: meta,
      content_markdown: md,
      content_html: `<h2>${title}</h2><p>${meta}</p>`,
      image_url: `https://assets.acmeapi.example/blog/${slug}-signature-cover.webp`,
      image_local_path: null,
      image_alt: `${title} featured cover diagram`,
      tags_json: JSON.stringify([sk.article_type, sk.article_subtype]),
      seo_score: score.score,
      seo_breakdown_json: JSON.stringify(score),
      fact_audit_json: JSON.stringify({ passed: true, violations: [] }),
      slop_lint_json: JSON.stringify(computeLocalSlopLint(title, meta, md)),
      word_count: score.word_count,
      status: "ready",
      published_at: null,
      publish_error: null,
      created_at: now,
      updated_at: now,
    };
    mockStore.articles.unshift(art);
    mockStore.scheduledKeywords[skIdx] = {
      ...sk,
      status: "completed",
      article_id: art.id,
      updated_at: now,
    };
    return art;
  },

  async listArticles(productId: string): Promise<Article[]> {
    if (isTauriRuntime()) {
      return invoke<Article[]>("list_articles", { productId });
    }
    return mockStore.articles.filter((a) => a.product_id === productId);
  },

  async getArticle(articleId: string): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("get_article", { articleId });
    }
    const found = mockStore.articles.find((a) => a.id === articleId);
    if (!found) throw new Error(`Article not found: ${articleId}`);
    return { ...found };
  },

  async listArticleRevisions(articleId: string): Promise<ArticleRevision[]> {
    if (isTauriRuntime()) {
      return invoke<ArticleRevision[]>("list_article_revisions", { articleId });
    }
    return mockStore.revisions.filter((r) => r.article_id === articleId);
  },

  async saveArticleEdits(
    articleId: string,
    input: SaveArticleEditsInput
  ): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("save_article_edits", { articleId, input });
    }
    const idx = mockStore.articles.findIndex((a) => a.id === articleId);
    if (idx < 0) throw new Error("Article not found");
    const prev = mockStore.articles[idx];
    const title = input.title ?? prev.title;
    const slug = input.slug ?? prev.slug;
    const meta = input.meta_description ?? prev.meta_description;
    const md = input.content_markdown ?? prev.content_markdown;
    const alt = input.image_alt ?? prev.image_alt;
    const score = computeLocalSeoScore({
      keyword: prev.keyword,
      title,
      slug,
      meta_description: meta,
      content_markdown: md,
      image_alt: alt,
      has_cover_image: Boolean(input.image_url ?? prev.image_url),
    });
    const slop = computeLocalSlopLint(title, meta, md);
    const effectiveFactAudit: FactAuditReport = input.fact_audit
      ? {
          passed: input.fact_audit.passed && input.fact_audit.violations.length === 0,
          violations: input.fact_audit.violations,
        }
      : parseFactAuditFailClosed(prev.fact_audit_json);
    const requestedStatus = input.status ?? prev.status;
    const status: ArticleStatus =
      requestedStatus === "ready" && (!effectiveFactAudit.passed || !slop.passed)
        ? "draft"
        : requestedStatus;
    const updated: Article = {
      ...prev,
      title,
      slug,
      meta_description: meta,
      content_markdown: md,
      image_alt: alt,
      image_url: input.image_url ?? prev.image_url,
      tags_json: input.tags ? JSON.stringify(input.tags) : prev.tags_json,
      status,
      seo_score: score.score,
      seo_breakdown_json: JSON.stringify(score),
      fact_audit_json: JSON.stringify(effectiveFactAudit),
      slop_lint_json: JSON.stringify(slop),
      word_count: score.word_count,
      updated_at: new Date().toISOString(),
    };
    mockStore.articles[idx] = updated;
    return { ...updated };
  },

  async scoreArticleLive(request: LiveScoreRequest): Promise<SeoScoreReport> {
    if (isTauriRuntime()) {
      return invoke<SeoScoreReport>("score_article_live", { request });
    }
    return computeLocalSeoScore(request);
  },

  async lintSlopLive(
    title: string,
    metaDescription: string,
    contentMarkdown: string
  ): Promise<SlopLintReport> {
    if (isTauriRuntime()) {
      return invoke<SlopLintReport>("lint_slop_live", {
        title,
        metaDescription,
        contentMarkdown,
      });
    }
    return computeLocalSlopLint(title, metaDescription, contentMarkdown);
  },

  async regenerateCover(
    articleId: string,
    style?: string | null
  ): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("regenerate_cover", {
        articleId,
        style: style ?? null,
      });
    }
    const idx = mockStore.articles.findIndex((a) => a.id === articleId);
    if (idx < 0) throw new Error("Article not found");
    const chosen = style || "signature";
    mockStore.articles[idx] = {
      ...mockStore.articles[idx],
      image_url: `https://assets.acmeapi.example/blog/${mockStore.articles[idx].slug}-${chosen}-cover.webp`,
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.articles[idx] };
  },

  async publishArticle(
    articleId: string,
    integrationId?: string | null,
    mode: PublishMode = "create",
    force = false
  ): Promise<PublishReceipt> {
    if (isTauriRuntime()) {
      return invoke<PublishReceipt>("publish_article", {
        articleId,
        integrationId: integrationId ?? null,
        mode,
        force,
      });
    }
    const idx = mockStore.articles.findIndex((a) => a.id === articleId);
    if (idx < 0) throw new Error(`Article not found: ${articleId}`);
    const target = mockStore.articles[idx];
    const factAudit = parseFactAuditFailClosed(target.fact_audit_json);
    if (!force && !factAudit.passed) {
      throw new Error(
        "cannot publish article: Business Knowledge fact audit failed or is malformed (resolve violations or pass --force)"
      );
    }
    const storedSlop = parseSlopLintFailClosed(target.slop_lint_json);
    const liveSlop = computeLocalSlopLint(
      target.title,
      target.meta_description,
      target.content_markdown
    );
    if (!force && (!storedSlop.passed || !liveSlop.passed)) {
      throw new Error(
        "cannot publish article: active no-ai-slop violations detected in content"
      );
    }
    const wasBlocked = !factAudit.passed || !storedSlop.passed || !liveSlop.passed;
    const now = new Date().toISOString();
    mockStore.articles[idx] = {
      ...target,
      status: "published",
      published_at: target.published_at ?? now,
      publish_error: null,
      force_published: Boolean(force && wasBlocked) || Boolean(target.force_published),
      force_published_at:
        force && wasBlocked ? now : (target.force_published_at ?? null),
      updated_at: now,
    };
    const intg =
      mockStore.integrations.find(
        (i) => i.id === integrationId || (i.product_id === target.product_id && i.is_default)
      ) ?? mockStore.integrations[0];
    return {
      integration_id: intg?.id ?? "int-mock",
      integration_kind: intg?.kind ?? "local_markdown",
      mode,
      delivered_at: now,
      remote_id: target.id,
      remote_url: null,
      status_code: 200,
      local_paths: [],
      message:
        force && wasBlocked
          ? "Force-published article successfully."
          : "Published article successfully.",
    };
  },

  async getGscConnection(productId: string): Promise<GscConnection | null> {
    if (isTauriRuntime()) {
      return invoke<GscConnection | null>("get_gsc_connection", { productId });
    }
    return (
      mockStore.gscConnections.find((c) => c.product_id === productId) ?? null
    );
  },

  async upsertGscConnection(
    connection: GscConnection,
    credentialsJson?: string | null
  ): Promise<GscConnection> {
    if (isTauriRuntime()) {
      return invoke<GscConnection>("upsert_gsc_connection", {
        request: {
          connection,
          credentials_json: credentialsJson ?? null,
        },
      });
    }
    const now = new Date().toISOString();
    const saved: GscConnection = {
      ...connection,
      id: connection.id || nextMockId("gsc"),
      updated_at: now,
    };
    const idx = mockStore.gscConnections.findIndex(
      (c) => c.product_id === connection.product_id
    );
    if (idx >= 0) mockStore.gscConnections[idx] = saved;
    else mockStore.gscConnections.push(saved);
    return saved;
  },

  async deleteGscConnection(productId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_gsc_connection", { productId });
    }
    mockStore.gscConnections = mockStore.gscConnections.filter(
      (c) => c.product_id !== productId
    );
  },

  async listGscMetrics(productId: string): Promise<GscPageMetric[]> {
    if (isTauriRuntime()) {
      return invoke<GscPageMetric[]>("list_gsc_metrics", { productId });
    }
    return mockStore.gscMetrics.filter((m) => m.product_id === productId);
  },

  async syncGsc(productId: string): Promise<GscPageMetric[]> {
    if (isTauriRuntime()) {
      return invoke<GscPageMetric[]>("sync_gsc", { productId });
    }
    return mockStore.gscMetrics.filter((m) => m.product_id === productId);
  },

  async discoverImprovements(productId: string): Promise<ImprovementTask[]> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask[]>("discover_improvements", { productId });
    }
    return mockStore.improvements.filter((t) => t.product_id === productId);
  },

  async listImprovements(productId: string): Promise<ImprovementTask[]> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask[]>("list_improvements", { productId });
    }
    return mockStore.improvements.filter((t) => t.product_id === productId);
  },

  async backfillImprovementBaseline(taskId: string): Promise<ImprovementTask> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask>("backfill_improvement_baseline", { taskId });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    if (idx < 0) throw new Error("Improvement task not found");
    mockStore.improvements[idx] = {
      ...mockStore.improvements[idx],
      baseline_markdown:
        mockStore.improvements[idx].baseline_markdown ||
        "## Extracted Live Article\n\nExtracted `<article>` HTML into clean GFM Markdown.",
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.improvements[idx] };
  },

  async updateImprovementBaseline(
    taskId: string,
    markdown: string
  ): Promise<ImprovementTask> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask>("update_improvement_baseline", {
        taskId,
        markdown,
      });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    if (idx < 0) throw new Error("Improvement task not found");
    mockStore.improvements[idx] = {
      ...mockStore.improvements[idx],
      baseline_markdown: markdown,
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.improvements[idx] };
  },

  async generateImprovementBrief(taskId: string): Promise<RewriteBrief> {
    if (isTauriRuntime()) {
      return invoke<RewriteBrief>("generate_improvement_brief", { taskId });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    if (idx < 0) throw new Error("Improvement task not found");
    const existing = mockStore.improvements[idx].rewrite_brief_json;
    if (existing) return JSON.parse(existing) as RewriteBrief;
    const brief: RewriteBrief = {
      target_keyword: mockStore.improvements[idx].slug.replace(/-/g, " "),
      secondary_queries: [],
      diagnosis: "Expand technical benchmark section and sharpen meta CTR hook.",
      recommended_title: `Updated: ${mockStore.improvements[idx].slug}`,
      recommended_meta_description:
        "Updated benchmark guide with verified SLA metrics and GFM comparison tables.",
      sections_to_add_or_expand: ["Add benchmark table"],
      sections_to_tighten_or_remove: [],
      fact_grounding_notes: ["99.95% uptime SLA"],
      cta_and_internal_link_plan: "Link to /pricing",
    };
    mockStore.improvements[idx].rewrite_brief_json = JSON.stringify(brief);
    return brief;
  },

  async updateImprovementBrief(
    taskId: string,
    brief: RewriteBrief
  ): Promise<ImprovementTask> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask>("update_improvement_brief", {
        taskId,
        brief,
      });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    if (idx < 0) throw new Error("Improvement task not found");
    mockStore.improvements[idx] = {
      ...mockStore.improvements[idx],
      rewrite_brief_json: JSON.stringify(brief),
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.improvements[idx] };
  },

  async executeImprovement(taskId: string): Promise<ImprovementTask> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask>("execute_improvement", { taskId });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    if (idx < 0) throw new Error("Improvement task not found");
    mockStore.improvements[idx] = {
      ...mockStore.improvements[idx],
      status: "awaiting_review",
      rewritten_markdown:
        mockStore.improvements[idx].rewritten_markdown ||
        "## Rewritten Section\n\nFact-grounded rewrite with benchmark table.",
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.improvements[idx] };
  },

  async approveImprovement(
    taskId: string,
    integrationId?: string | null
  ): Promise<PublishReceipt> {
    if (isTauriRuntime()) {
      return invoke<PublishReceipt>("approve_improvement", {
        taskId,
        integrationId: integrationId ?? null,
      });
    }
    const idx = mockStore.improvements.findIndex((t) => t.id === taskId);
    const now = new Date().toISOString();
    if (idx >= 0) {
      mockStore.improvements[idx] = {
        ...mockStore.improvements[idx],
        status: "approved_pushed",
        updated_at: now,
      };
    }
    return {
      integration_id: integrationId ?? "int-1",
      integration_kind: "outrank_webhook",
      mode: "update",
      delivered_at: now,
      remote_id: taskId,
      remote_url: mockStore.improvements[idx]?.page_url ?? null,
      status_code: 200,
      local_paths: [],
      message: "Delivered update_article webhook keyed by slug (HTTP 200)",
    };
  },

  async prepareCitationQuestions(
    productId: string
  ): Promise<AiCitationQuestion[]> {
    if (isTauriRuntime()) {
      return invoke<AiCitationQuestion[]>("prepare_citation_questions", {
        productId,
      });
    }
    return mockStore.citationQuestions.filter((q) => q.product_id === productId);
  },

  async addCitationQuestion(
    productId: string,
    question: string,
    persona?: string | null
  ): Promise<AiCitationQuestion> {
    if (isTauriRuntime()) {
      return invoke<AiCitationQuestion>("add_citation_question", {
        productId,
        question,
        persona: persona ?? null,
      });
    }
    const now = new Date().toISOString();
    const created: AiCitationQuestion = {
      id: nextMockId("cit-q"),
      product_id: productId,
      question,
      persona: persona ?? null,
      enabled: true,
      created_at: now,
      updated_at: now,
    };
    mockStore.citationQuestions.push(created);
    return created;
  },

  async toggleCitationQuestion(
    questionId: string,
    enabled: boolean
  ): Promise<AiCitationQuestion> {
    if (isTauriRuntime()) {
      return invoke<AiCitationQuestion>("toggle_citation_question", {
        questionId,
        enabled,
      });
    }
    const idx = mockStore.citationQuestions.findIndex((q) => q.id === questionId);
    if (idx < 0) throw new Error("Question not found");
    mockStore.citationQuestions[idx] = {
      ...mockStore.citationQuestions[idx],
      enabled,
      updated_at: new Date().toISOString(),
    };
    return mockStore.citationQuestions[idx];
  },

  async deleteCitationQuestion(questionId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_citation_question", { questionId });
    }
    mockStore.citationQuestions = mockStore.citationQuestions.filter(
      (q) => q.id !== questionId
    );
  },

  async listCitations(productId: string): Promise<CitationSummaryMatrix> {
    if (isTauriRuntime()) {
      return invoke<CitationSummaryMatrix>("list_citations", { productId });
    }
    return buildMockCitationMatrix(productId);
  },

  async runCitationsNow(
    productId: string,
    questionId?: string | null
  ): Promise<AiCitationRun[]> {
    if (isTauriRuntime()) {
      return invoke<AiCitationRun[]>("run_citations_now", {
        productId,
        questionId: questionId ?? null,
      });
    }
    const now = new Date().toISOString();
    const targets = mockStore.citationQuestions.filter(
      (q) =>
        q.product_id === productId &&
        q.enabled &&
        (!questionId || q.id === questionId)
    );
    const engines: CitationEngine[] = ["claude", "codex", "gemini"];
    const created: AiCitationRun[] = [];
    for (const q of targets) {
      for (const eng of engines) {
        const run: AiCitationRun = {
          id: nextMockId("run"),
          question_id: q.id,
          product_id: productId,
          engine: eng,
          named_product: eng !== "gemini",
          competitors_named_json: '["Apollo"]',
          cited_urls_json: '["https://g2.com/categories/data-enrichment"]',
          answer_text: `Live ${eng} grounded citation check complete.`,
          checked_at: now,
        };
        mockStore.citationRuns.push(run);
        created.push(run);
      }
    }
    return created;
  },

  async listIntegrations(productId: string): Promise<Integration[]> {
    if (isTauriRuntime()) {
      return invoke<Integration[]>("list_integrations", { productId });
    }
    return mockStore.integrations.filter((i) => i.product_id === productId);
  },

  async upsertIntegration(
    integration: Integration,
    secretValue?: string | null
  ): Promise<Integration> {
    if (isTauriRuntime()) {
      return invoke<Integration>("upsert_integration", {
        request: {
          integration,
          secret_value: secretValue ?? null,
        },
      });
    }
    const now = new Date().toISOString();
    const id = integration.id.trim() || nextMockId("int");
    const saved: Integration = {
      ...integration,
      id,
      secret_ref: secretValue ? `integration_${id}` : integration.secret_ref,
      created_at: integration.created_at || now,
      updated_at: now,
    };
    const idx = mockStore.integrations.findIndex((i) => i.id === id);
    if (idx >= 0) mockStore.integrations[idx] = saved;
    else mockStore.integrations.push(saved);
    return saved;
  },

  async deleteIntegration(integrationId: string): Promise<void> {
    if (isTauriRuntime()) {
      return invoke<void>("delete_integration", { integrationId });
    }
    mockStore.integrations = mockStore.integrations.filter(
      (i) => i.id !== integrationId
    );
  },

  async testIntegrationWebhook(integrationId: string): Promise<PublishReceipt> {
    if (isTauriRuntime()) {
      return invoke<PublishReceipt>("test_integration_webhook", {
        integrationId,
      });
    }
    const found = mockStore.integrations.find((i) => i.id === integrationId);
    if (!found) {
      throw new Error(`Integration not found: ${integrationId}`);
    }
    if (found.kind !== "outrank_webhook") {
      throw new Error(
        "test webhook delivery is only supported for outrank_webhook integrations"
      );
    }
    return {
      integration_id: integrationId,
      integration_kind: found.kind,
      mode: "create",
      delivered_at: new Date().toISOString(),
      remote_id: "test-ping",
      remote_url: null,
      status_code: 200,
      local_paths: [],
      message: "Test delivery succeeded (HTTP 200 OK)",
    };
  },

  async installCliToPath(): Promise<InstallCliOutcome> {
    if (isTauriRuntime()) {
      return invoke<InstallCliOutcome>("install_cli_to_path");
    }
    return {
      installed_path: "/Users/operator/.local/bin/outwriter",
      target_dir: "/Users/operator/.local/bin",
      already_in_path: true,
      path_updated: false,
      shell_hint: null,
    };
  },

  async saveS3Credentials(
    productId: string,
    accessKeyId: string,
    secretAccessKey: string
  ): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>("save_s3_credentials", {
        productId,
        accessKeyId,
        secretAccessKey,
      });
    }
    const pid = productId.trim();
    const ak = accessKeyId.trim();
    const sk = secretAccessKey.trim();
    if (!pid || !ak || !sk) {
      throw new Error(
        "S3 Access Key ID and Secret Access Key must both be non-empty"
      );
    }
    const ref = `s3_${pid}`;
    mockStore.s3Secrets[ref] = {
      access_key_id: ak,
      secret_access_key: sk,
    };
    return ref;
  },

  async runSchedulerTickNow(): Promise<TickSummary> {
    if (isTauriRuntime()) {
      return invoke<TickSummary>("run_scheduler_tick_now");
    }
    return {
      ticked_at: new Date().toISOString(),
      scheduler_enabled: mockStore.machineSettings.scheduler_enabled,
      keywords_claimed: 0,
      articles_generated: 0,
      articles_published: 0,
      skipped_already_live: 0,
      keywords_failed: 0,
      improvements_processed: 0,
      improvements_failed: 0,
      generated_article_ids: [],
      published_article_ids: [],
      already_live_keyword_ids: [],
      processed_improvement_ids: [],
      errors: [],
    };
  },

  async readLocalAssetDataUrl(
    assetRef?: string | null
  ): Promise<string | null> {
    const trimmed = (assetRef ?? "").trim();
    if (
      !trimmed ||
      trimmed.startsWith("https://") ||
      trimmed.startsWith("http://") ||
      trimmed.startsWith("data:image/")
    ) {
      return null;
    }
    if (isTauriRuntime()) {
      return invoke<string | null>("read_local_asset_data_url", {
        assetRef: trimmed,
      });
    }
    return mockStore.logoDataUrls[trimmed] ?? null;
  },

  async reauditArticleFacts(articleId: string): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("reaudit_article_facts", { articleId });
    }
    const idx = mockStore.articles.findIndex((a) => a.id === articleId);
    if (idx < 0) throw new Error(`Article not found: ${articleId}`);
    const now = new Date().toISOString();
    mockStore.articles[idx] = {
      ...mockStore.articles[idx],
      fact_audit_json: JSON.stringify({ passed: true, violations: [] }),
      status:
        mockStore.articles[idx].status === "human_review" ||
        mockStore.articles[idx].status === "draft"
          ? "ready"
          : mockStore.articles[idx].status,
      updated_at: now,
    };
    return { ...mockStore.articles[idx] };
  },

  async transitionArticleStatus(
    articleId: string,
    status: ArticleStatus
  ): Promise<Article> {
    if (isTauriRuntime()) {
      return invoke<Article>("transition_article_status", {
        articleId,
        status,
      });
    }
    const idx = mockStore.articles.findIndex((a) => a.id === articleId);
    if (idx < 0) throw new Error(`Article not found: ${articleId}`);
    const art = mockStore.articles[idx];
    if (status === "ready") {
      const factAudit = parseFactAuditFailClosed(art.fact_audit_json);
      if (!factAudit.passed) {
        throw new Error(
          "cannot mark article Ready: resolve Business Knowledge fact-audit violations or use Force Push"
        );
      }
    }
    mockStore.articles[idx] = {
      ...art,
      status,
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.articles[idx] };
  },

  async setKeywordHumanReviewHold(
    scheduledId: string,
    hold: boolean
  ): Promise<ScheduledKeyword> {
    if (isTauriRuntime()) {
      return invoke<ScheduledKeyword>("set_keyword_human_review_hold", {
        scheduledId,
        hold,
      });
    }
    const idx = mockStore.scheduledKeywords.findIndex(
      (s) => s.id === scheduledId
    );
    if (idx < 0) throw new Error(`Scheduled keyword not found: ${scheduledId}`);
    mockStore.scheduledKeywords[idx] = {
      ...mockStore.scheduledKeywords[idx],
      hold_for_human_review: hold,
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.scheduledKeywords[idx] };
  },

  async uploadProductLogo(
    productId: string,
    variant: "light" | "dark",
    filename: string,
    dataBase64: string
  ): Promise<Product> {
    if (isTauriRuntime()) {
      return invoke<Product>("upload_product_logo", {
        productId,
        variant,
        filename,
        dataBase64,
      });
    }
    const idx = mockStore.products.findIndex((p) => p.id === productId);
    if (idx < 0) throw new Error(`Product not found: ${productId}`);
    const ext = filename.split(".").pop()?.toLowerCase() || "png";
    const rel = `./assets/logos/${productId}-${variant}.${ext}`;
    const mime =
      ext === "svg"
        ? "image/svg+xml"
        : ext === "webp"
          ? "image/webp"
          : "image/png";
    const dataUrl = dataBase64.startsWith("data:")
      ? dataBase64
      : `data:${mime};base64,${dataBase64}`;
    mockStore.logoDataUrls[rel] = dataUrl;
    mockStore.products[idx] = {
      ...mockStore.products[idx],
      ...(variant === "light"
        ? { logo_light_path: rel }
        : { logo_dark_path: rel }),
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.products[idx] };
  },

  async deleteProductLogo(
    productId: string,
    variant: "light" | "dark"
  ): Promise<Product> {
    if (isTauriRuntime()) {
      return invoke<Product>("delete_product_logo", { productId, variant });
    }
    const idx = mockStore.products.findIndex((p) => p.id === productId);
    if (idx < 0) throw new Error(`Product not found: ${productId}`);
    mockStore.products[idx] = {
      ...mockStore.products[idx],
      ...(variant === "light"
        ? { logo_light_path: null }
        : { logo_dark_path: null }),
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.products[idx] };
  },

  async getScalablePagesOverview(
    productId: string
  ): Promise<ScalablePagesOverview> {
    if (isTauriRuntime()) {
      return invoke<ScalablePagesOverview>("get_scalable_pages_overview", {
        productId,
      });
    }
    const product = mockStore.products.find((p) => p.id === productId);
    let cfgMap: Record<string, ScalableHubConfig> = {};
    try {
      cfgMap = JSON.parse(product?.scalable_hubs_config_json || "{}") as Record<
        string,
        ScalableHubConfig
      >;
    } catch {
      cfgMap = {};
    }
    const defs: {
      id: ContentCollection;
      label: string;
      description: string;
      prefix: string;
      playbookId: string | null;
    }[] = [
      {
        id: "glossary",
        label: "Glossary / What Is",
        description: "Definitional terms and core domain concepts.",
        prefix: "/glossary",
        playbookId: "glossary",
      },
      {
        id: "alternatives",
        label: "Alternatives",
        description: "High-intent competitor alternative pages.",
        prefix: "/alternatives",
        playbookId: "alternatives",
      },
      {
        id: "comparison",
        label: "Comparisons (Vs)",
        description: "Head-to-head product comparisons.",
        prefix: "/comparison",
        playbookId: "vs_comparison",
      },
      {
        id: "templates",
        label: "Templates & Library",
        description: "Ready-to-use workflow templates.",
        prefix: "/templates",
        playbookId: null,
      },
      {
        id: "use_cases",
        label: "Use Cases & Solutions",
        description: "Persona and industry landing pages.",
        prefix: "/use-cases",
        playbookId: "use_case",
      },
      {
        id: "integrations",
        label: "Integrations",
        description: "Stack integration workflow pages.",
        prefix: "/integrations",
        playbookId: "integrations",
      },
      {
        id: "playbooks",
        label: "SEO Playbooks & Guides",
        description: "Programmatic guides and roundups.",
        prefix: "/playbooks",
        playbookId: "best_of",
      },
      {
        id: "pricing",
        label: "Cost & Pricing",
        description: "Pricing and ROI breakdowns.",
        prefix: "/pricing",
        playbookId: "cost_pricing",
      },
    ];
    const items: ScalablePageItem[] = [];
    for (const sk of mockStore.scheduledKeywords.filter(
      (s) => s.product_id === productId && !s.article_id
    )) {
      const col = sk.content_collection ?? "blog";
      if (col === "blog") continue;
      items.push({
        id: sk.id,
        source_kind: "scheduled_keyword",
        hub_id: col,
        title: sk.keyword,
        keyword: sk.keyword,
        url_or_path: sk.target_path_prefix || `/${col}`,
        stage: sk.hold_for_human_review ? "human_review" : "planned",
        status_label: sk.hold_for_human_review ? "Human Review Hold" : sk.status,
        scheduled_date: sk.utc_scheduled_date,
        article_id: null,
        scheduled_keyword_id: sk.id,
        improvement_task_id: null,
        gsc_clicks: null,
        gsc_impressions: null,
        gsc_avg_position: null,
        needs_update_reason: null,
        updated_at: sk.updated_at,
      });
    }
    for (const art of mockStore.articles.filter(
      (a) => a.product_id === productId
    )) {
      const col = art.content_collection ?? "blog";
      if (col === "blog") continue;
      items.push({
        id: art.id,
        source_kind: "article",
        hub_id: col,
        title: art.title,
        keyword: art.keyword,
        url_or_path: `${art.target_path_prefix || `/${col}`}/${art.slug}`,
        stage:
          art.status === "published"
            ? "live"
            : art.status === "human_review" || art.status === "publish_failed"
              ? "human_review"
              : "in_review",
        status_label: art.status,
        scheduled_date: null,
        article_id: art.id,
        scheduled_keyword_id: art.scheduled_keyword_id,
        improvement_task_id: null,
        gsc_clicks: null,
        gsc_impressions: null,
        gsc_avg_position: null,
        needs_update_reason: null,
        updated_at: art.updated_at,
      });
    }
    for (const kw of mockStore.storedKeywords.filter(
      (k) => k.product_id === productId
    )) {
      const col = kw.content_collection ?? "blog";
      if (col === "blog") continue;
      items.push({
        id: kw.id,
        source_kind: "stored_keyword",
        hub_id: col,
        title: kw.keyword,
        keyword: kw.keyword,
        url_or_path: kw.target_path_prefix || `/${col}`,
        stage: "backlog",
        status_label: "Backlog Idea",
        scheduled_date: null,
        article_id: null,
        scheduled_keyword_id: null,
        improvement_task_id: null,
        gsc_clicks: null,
        gsc_impressions: null,
        gsc_avg_position: null,
        needs_update_reason: null,
        updated_at: kw.updated_at,
      });
    }
    const hubs: ScalableHubSummary[] = defs.map((d) => {
      const cfg = cfgMap[d.id] ?? { enabled: false, dismissed: false };
      const hubItems = items.filter((i) => i.hub_id === d.id);
      const status =
        cfg.dismissed && hubItems.length === 0 && !cfg.enabled
          ? "dismissed"
          : hubItems.length > 0 || cfg.enabled
            ? "active"
            : "recommended";
      return {
        hub_id: d.id,
        label: d.label,
        description: d.description,
        default_path_prefix: d.prefix,
        effective_path_prefix: cfg.target_path_prefix || d.prefix,
        playbook_id: d.playbookId,
        research_prompt: `Plan ${d.label} pages.`,
        status,
        recommended_reason:
          status === "recommended"
            ? `${product?.name ?? "Workspace"} has no ${d.label} pages yet.`
            : null,
        live_count: hubItems.filter(
          (i) => i.stage === "live" || i.stage === "needs_update"
        ).length,
        backlog_count: hubItems.filter((i) => i.stage === "backlog").length,
        planned_count: hubItems.filter((i) => i.stage === "planned").length,
        in_review_count: hubItems.filter((i) => i.stage === "in_review").length,
        human_review_count: hubItems.filter((i) => i.stage === "human_review")
          .length,
        needs_update_count: hubItems.filter((i) => i.stage === "needs_update")
          .length,
        config: cfg,
      };
    });
    return { product_id: productId, hubs, items };
  },

  async updateScalableHubConfig(
    productId: string,
    hubId: ContentCollection,
    config: ScalableHubConfig
  ): Promise<Product> {
    if (isTauriRuntime()) {
      return invoke<Product>("update_scalable_hub_config", {
        productId,
        hubId,
        config,
      });
    }
    const idx = mockStore.products.findIndex((p) => p.id === productId);
    if (idx < 0) throw new Error(`Product not found: ${productId}`);
    const existing = JSON.parse(
      mockStore.products[idx].scalable_hubs_config_json || "{}"
    ) as Record<string, ScalableHubConfig>;
    existing[hubId] = config;
    mockStore.products[idx] = {
      ...mockStore.products[idx],
      scalable_hubs_config_json: JSON.stringify(existing),
      updated_at: new Date().toISOString(),
    };
    return { ...mockStore.products[idx] };
  },

  async quickAddScalablePages(
    req: QuickAddScalablePagesRequest
  ): Promise<QuickAddScalablePagesResult> {
    if (isTauriRuntime()) {
      return invoke<QuickAddScalablePagesResult>("quick_add_scalable_pages", {
        req,
      });
    }
    const now = new Date().toISOString();
    const clean = req.terms.map((t) => t.trim()).filter(Boolean);
    if (req.schedule_on_calendar) {
      const created: ScheduledKeyword[] = clean.map((term, i) => ({
        id: `sched-scale-${Date.now()}-${i}`,
        product_id: req.product_id,
        keyword: term,
        search_volume: null,
        demand_tier: "medium",
        difficulty: 30,
        opportunity_score: 75,
        volume_source: "autocomplete_serp",
        article_type: "guide",
        article_subtype: "reference",
        target_length: "auto",
        quality_questions_json: "[]",
        generation_source: "playbook",
        generation_context: req.hub_id,
        utc_scheduled_date:
          req.start_date_utc || new Date().toISOString().slice(0, 10),
        slot_index: i % 3,
        quality_answers_json: "{}",
        status: "scheduled",
        article_id: null,
        error_message: null,
        hold_for_human_review: false,
        content_collection: req.hub_id,
        target_path_prefix: req.target_path_prefix ?? `/${req.hub_id}`,
        created_at: now,
        updated_at: now,
      }));
      mockStore.scheduledKeywords.push(...created);
      return { added_to_backlog: 0, scheduled: created };
    }
    for (const term of clean) {
      mockStore.storedKeywords.push({
        id: `kw-scale-${Date.now()}-${Math.random()}`,
        product_id: req.product_id,
        keyword: term,
        search_volume: null,
        demand_tier: "medium",
        difficulty: 30,
        opportunity_score: 75,
        volume_source: "autocomplete_serp",
        article_type: "guide",
        article_subtype: "reference",
        target_length: "auto",
        quality_questions_json: "[]",
        generation_source: "playbook",
        generation_context: req.hub_id,
        content_collection: req.hub_id,
        target_path_prefix: req.target_path_prefix ?? `/${req.hub_id}`,
        created_at: now,
        updated_at: now,
      });
    }
    return { added_to_backlog: clean.length, scheduled: [] };
  },

  async verifyCmsSchema(
    productId: string,
    hubId: ContentCollection,
    integrationId?: string | null,
    cmsCollectionOverride?: string | null
  ): Promise<CmsSchemaCheckReport> {
    if (isTauriRuntime()) {
      return invoke<CmsSchemaCheckReport>("verify_cms_schema", {
        productId,
        hubId,
        integrationId: integrationId ?? null,
        cmsCollectionOverride: cmsCollectionOverride ?? null,
      });
    }
    const target = (cmsCollectionOverride || hubId).trim();
    const intg =
      mockStore.integrations.find(
        (i) => i.id === integrationId || (i.product_id === productId && i.is_default)
      ) ?? null;
    return {
      integration_id: intg?.id ?? null,
      integration_kind: intg?.kind ?? null,
      target_collection: target,
      status: intg ? "missing_schema" : "unconfigured",
      summary: intg
        ? `Collection \`${target}\` is not yet created in ${intg.name}.`
        : "No CMS integration configured.",
      checks: [
        {
          field: "collection",
          status: "missing",
          detail: `${target} not found`,
        },
      ],
      recommended_schema_snippet: `// Schema for ${target}\nexport const ${hubId}Schema = { name: '${target}', type: 'document' };`,
      setup_instructions: [
        `Create the \`${target}\` schema/collection in your CMS and click Verify Schema again.`,
      ],
      checked_at: new Date().toISOString(),
    };
  },

  async createManualImprovementTask(
    productId: string,
    pageUrl: string
  ): Promise<ImprovementTask> {
    if (isTauriRuntime()) {
      return invoke<ImprovementTask>("create_manual_improvement_task", {
        productId,
        pageUrl,
      });
    }
    const now = new Date().toISOString();
    const task: ImprovementTask = {
      id: `imp-manual-${Date.now()}`,
      product_id: productId,
      article_id: null,
      page_url: pageUrl,
      slug: pageUrl.split("/").filter(Boolean).pop() || "page",
      opportunity_type: "content_decay",
      projected_clicks: 0,
      baseline_markdown: null,
      rewrite_brief_json: null,
      rewritten_markdown: null,
      rewritten_title: null,
      rewritten_meta: null,
      status: "candidate",
      scheduled_for: null,
      created_at: now,
      updated_at: now,
    };
    mockStore.improvements.push(task);
    return task;
  },

  async syncProductDesignSystem(
    productId: string,
    useCli = true
  ): Promise<DesignSystemSyncResult> {
    if (isTauriRuntime()) {
      return invoke<DesignSystemSyncResult>("sync_product_design_system", {
        productId,
        useCli,
      });
    }
    const found = mockStore.products.find((p) => p.id === productId);
    if (!found) throw new Error(`Product not found: ${productId}`);
    const tokens: BrandDesignTokens = {
      theme_mode: "light",
      canvas_bg: "#f8f9fe",
      surface_bg: "#ffffff",
      surface_alt_bg: "#f3f4ff",
      border_color: "#cbd5e1",
      grid_pattern: "dots",
      grid_color: "#cbd5e1",
      primary_accent: found.brand_color || "#4a3fd6",
      secondary_accent: "#818cf8",
      verified_accent: "#10b981",
      text_primary: "#0f172a",
      text_secondary: "#475569",
      heading_font: "Plus Jakarta Sans",
      body_font: "Inter",
      mono_font: "JetBrains Mono",
      badge_label: "// TECHNICAL GUIDE",
      illustration_rules:
        "Layered rounded UI cards and node connectors. Zero stock clip-art.",
    };
    const designMd = `# ${found.name} Brand Design System (DESIGN.md)\n\n\`\`\`json\n${JSON.stringify(tokens, null, 2)}\n\`\`\``;
    found.design_md = designMd;
    found.design_tokens_json = JSON.stringify(tokens);
    return {
      product: { ...found },
      tokens,
      design_md: designMd,
      saved_file_path: null,
    };
  },
};
