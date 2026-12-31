# Design Doc: Business-Facts Review & Force Push, Uploaded Brand Logos, Calendar Kanban + Human Review, and Scalable Landing Pages

## 1. Intent & Why
Four operational gaps currently block smooth automated publishing across RichAPI, TexAu, and customer workspaces:
1. **Business-facts dead-end:** Articles failing Stage 4 (`FactAuditor`) land silently in `draft`, `save_article_edits` never re-audits edited text (keeping stale `passed: false`), and the UI exposes neither Re-Audit nor Force Push—causing Update/Publish to fail with a generic error even after fixes.
2. **Wrong cover logos:** `covers.rs` hardcodes a 5-bar audio waveform icon in `Signature` covers and uses plain monospace text pills in the other 3 styles instead of the customer's real logo.
3. **No visual workflow or Human Review gate:** Content Planner only shows a monthly calendar and backlog table, with no Kanban pipeline or way to pause an item in Human Review and auto-publish upon moving it to Published.
4. **No visibility or CMS guidance for Scalable Landing Pages:** Glossary terms, comparisons, alternatives, templates, use cases, integrations, playbooks, and pricing pages have no dedicated home, status/freshness visibility, missing-hub recommendations, or CMS schema validation before publishing.

## 2. Goals, Non-Goals & Anti-Goals
- **Goals:**
  - Surface fact-audit blocks via an in-app review popup with **Open in Editor**, **Re-run Fact Audit**, and **Force Push ("Okay, go ahead and publish")**.
  - Deterministically composite customer-uploaded SVG/PNG/WebP logos in Rust across all 4 cover layouts and `ExternalApiImageProvider` outputs.
  - Add a 5-column Kanban board to Content Planner with automated-by-default flow, `Human Review` pause semantics, and drag-to-Published auto-publish.
  - Add a **Scalable Landing Pages** sidebar hub unifying live crawled pages, GSC freshness/refresh detection, recommended missing hubs, creation/playbooks, per-hub CMS routing overrides, and token-authenticated **CMS Schema Verification & Setup Guidance**.
- **Non-Goals:**
  - Adding a workspace-wide "always pause every article in Human Review" toggle.
  - Asking AI image generators to draw brand logos via prompt.
  - Building a separate editor/publishing engine outside OutWriter's unified article pipeline.
- **Anti-Goals:**
  - Silently bypassing business-facts checks without explicit Force Push confirmation and audit trail.
  - Duplicating article status across separate tables that drift from the scheduler or CLI.
  - Publishing to an unverified/missing CMS collection and failing cryptically mid-request.

## 3. Global Constraints
- Follow all `AGENTS.md` invariants: typed `EngineError`, no `.unwrap()`/`.expect()` in non-test library code, secrets strictly in `Vault` (never returned to UI), `resvg` + `bundled_fontdb()` + `sanitize_artwork_svg`, SQLite migrations in `crates/outwriter-engine/migrations/`, `.ow-*` UI primitives, `role="alert"` error banners.
- Work on a fresh branch created from `origin/main` (`feat/kanban-logos-scalable-pages-fact-review`).
- No AI attribution in commits, PRs, or files.
- Full verification must pass: `pnpm typecheck && pnpm test --run && pnpm build` and `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`.

## 4. Chosen Approaches
- **Cover Logos — 1A (Deterministic Rust Compositing):** Upload logos to `<data_dir>/assets/logos/`, persist refs on `products`, sanitize SVG logos or alpha-composite PNG/WebP logos in Rust onto the `2400×1260` RGBA buffer (including external image API outputs).
- **Kanban & Scalable Landing Pages — 3A (Unified Inventory + Pipeline):** Extend `articles` and `scheduled_keywords` as the single source of truth; overlay crawled `link_targets`, `gsc_page_metrics`, and `improvement_tasks` for live status and refresh signals.

## 5. Detailed Design

### Schema Migration (`0006_human_review_logos_and_scalable_pages.sql`) & Bundle Sync
- **`products`:** add `logo_light_path TEXT`, `logo_dark_path TEXT`, `logo_has_wordmark INTEGER NOT NULL DEFAULT 0`, `scalable_hubs_config_json TEXT NOT NULL DEFAULT '{}'`.
- **`scheduled_keywords`:** add `hold_for_human_review INTEGER NOT NULL DEFAULT 0`, `content_collection TEXT NOT NULL DEFAULT 'blog'`, `target_path_prefix TEXT`.
- **`keywords_storage`:** add `content_collection TEXT NOT NULL DEFAULT 'blog'`, `target_path_prefix TEXT`.
- **`articles` (SQLite table rebuild preserving all rows/indexes):**
  - Expand `status` CHECK to `('draft', 'human_review', 'ready', 'published', 'publish_failed')`.
  - Add `force_published INTEGER NOT NULL DEFAULT 0`, `force_published_at TEXT`, `content_collection TEXT NOT NULL DEFAULT 'blog'`, `target_path_prefix TEXT`.
  - Migrate existing `draft` articles whose `fact_audit_json LIKE '%"passed":false%'` to `human_review`.
- **`improvement_tasks`:** add `is_manual INTEGER NOT NULL DEFAULT 0` so manually created refresh tasks for scalable landing pages are never deleted by automatic candidate cleanup.
- **`sync.rs`:** serialize all new fields with `#[serde(default)]` for backwards compatibility with older `.outwriter.json` bundles, and embed optional base64 logo assets on export/import.

### Track 1: Business-Facts Review Popup, Re-Audit & Force Push
- **Engine (`articles/pipeline.rs`):**
  - At the end of `generate_for_scheduled`: if `scheduled.hold_for_human_review` OR `!fact_audit.passed` OR `!slop_lint.passed`, save `status = ArticleStatus::HumanReview`; otherwise `ArticleStatus::Ready`.
  - Add `reaudit_article_facts(article_id)`: runs Stage 4 (`FactAuditor`) against the article's current `title`, `meta_description`, `content_markdown` + enabled `KnowledgeFact`s, persists fresh `fact_audit_json`, writes an `article_revisions` row (`reason: "manual_fact_reaudit"`), re-runs `lint_slop`, and promotes `draft`/`human_review` → `ready` if both pass.
  - Update `save_article_edits`: accept `ArticleStatus::HumanReview`; when `Ready` is requested while fact/slop gates fail, persist `ArticleStatus::HumanReview` instead of `Draft`.
- **Publisher & Scheduler (`publishers/mod.rs`, `scheduler.rs`):**
  - Expose `force: Option<bool>` on Tauri `publish_article` IPC and CLI. When `force == true` bypasses a failed gate, set `force_published = 1`, `force_published_at = now`, `status = 'published'`, `publish_error = NULL`, and record an `article_revisions` row (`reason: "force_published"`).
  - `SchedulerService::tick`: never auto-publish `ArticleStatus::HumanReview` or `hold_for_human_review == true`; add `blocked_article_ids: Vec<String>` to `TickSummary` when generation stops in `HumanReview` due to failed business facts/slop.
- **Desktop UI (`BusinessFactsReviewModal.tsx`, `ArticleEditorView.tsx`, `App.tsx`):**
  - Auto-triggered & reopenable popup: opens once per blocked article per session on workspace load or `scheduler:tick` (`blocked_article_ids`), and also opens whenever **Update/Publish** or **Kanban drag-to-Published** hits a fact-audit block. A persistent amber pill in the sidebar shows blocked count to reopen anytime.
  - Displays each violation's offending quote, explanation, and suggested fix.
  - Actions: **Open & Fix in Editor**, **Re-run Fact Audit**, and **Force Push ("Okay, go ahead and publish")**.

### Track 2: Deterministic Uploaded Customer Logos on Covers
- **Upload & Storage (`commands.rs`, `SettingsView.tsx`, `OnboardingWizard.tsx`):**
  - Add `upload_product_logo(product_id, variant: "light" | "dark", filename, data_base64)` and `delete_product_logo(product_id, variant)`.
  - Accept `.svg`, `.png`, `.webp` (max 2 MB); validate SVGs through `sanitize_artwork_svg` + `usvg::Tree::from_str` on upload; save to `<data_dir>/assets/logos/<product_id>-<variant>.<ext>`.
  - Extend `read_local_asset_data_url` to safely serve `assets/logos/*` with accurate MIME types (`image/svg+xml`, `image/png`, `image/webp`).
  - Add a **Brand Logo** card in Settings → Publishing & Style (and Onboarding).
- **Rust Cover Compositing (`visuals/covers.rs`, `visuals/mod.rs`, `providers/images.rs`):**
  - Delete the hardcoded 5-bar waveform from `compose_signature_layout`.
  - Pass `logo: Option<BrandLogoAsset>` in `CoverSpec` / `CoverImageRequest`.
  - SVG logo: sanitized and embedded directly into the top-left header slot.
  - PNG/WebP logo: decoded via `image`, proportionally scaled with `Lanczos3`, and alpha-composited via `image::imageops::overlay` onto the `2400×1260` RGBA image before encoding WebP/PNG.
  - No logo uploaded: clean monogram initial badge (`brand_hex`) + brand text pill.
  - `ExternalApiImageProvider`: post-composite the customer's logo onto the top-left corner with a subtle contrast pill after decoding.

### Track 3: Content Planner Kanban View + Human Review Gate
- **Planner Toolbar (`PlannerView.tsx`):** `Calendar` | `Kanban` | `Stored Keywords`.
- **5 Kanban Columns:** `Upcoming`, `In Review`, `Human Review`, `Completed / Ready`, `Published`.
- **Automation & Drag Rules:**
  - Automated until Human Review.
  - Dragging `Upcoming → Human Review` sets `hold_for_human_review = true`. On its scheduled date, the scheduler still auto-generates the draft, then lands it in `Human Review` and never auto-publishes it until moved manually.
  - Dragging `Human Review → Completed / Ready` allowed if gates pass; if gates fail, opens Business-Facts Review Modal.
  - Dragging `Human Review` or `Completed → Published` automatically triggers `publish_article`.

### Track 4: Scalable Landing Pages Sidebar Hub + CMS Schema Verification
- **Sidebar (`App.tsx`):** New **Scalable Landing Pages** view (`LayoutGrid`).
- **8 Canonical Hubs (`crates/outwriter-engine/src/scalable.rs`):** `glossary`, `alternatives`, `comparison`, `templates`, `use_cases`, `integrations`, `playbooks`, `pricing`.
- **Inventory, Recommendations & Refresh (`get_scalable_pages_overview`):** Aggregates crawled `link_targets`, `gsc_page_metrics`, `improvement_tasks`, `keywords_storage`, `scheduled_keywords`, and `articles`.
- **Per-Hub CMS Routing & Token-Authenticated Schema Verification (`publishers/schema_check.rs`):**
  - Per-hub overrides in `products.scalable_hubs_config_json`.
  - `verify_cms_schema(product_id, hub_id, integration_id?, cms_collection_override?)` uses Vault tokens server-side to verify Sanity, Payload, WordPress, Webhook, or Local Markdown targets and returns `CmsSchemaCheckReport` with copy-ready schema snippets and setup instructions.
  - Pre-publish gate checks schema before publishing scalable hub articles to remote CMSes.
