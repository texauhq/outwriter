# OutWriter: Business-Facts Force Push, Uploaded Brand Logos, Calendar Kanban + Human Review, and Scalable Landing Pages Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver four cohesive improvements on a fresh branch from `origin/main`: (1) Business-facts review popup, real re-audit, and Force Push override; (2) Deterministic Rust compositing of customer-uploaded brand logos across all cover styles; (3) Content Planner 5-column Kanban view with automated-by-default flow and Human Review pause semantics; and (4) a top-level "Scalable Landing Pages" sidebar hub with live/recommended inventory, Kanban + Table visibility, per-hub CMS overrides, and token-authenticated CMS schema verification & setup guides.

**Architecture:** Single-source-of-truth SQLite schema (`0006_human_review_logos_and_scalable_pages.sql`) extending `products`, `keywords_storage`, `scheduled_keywords`, `articles` (rebuilt to add `human_review` to CHECK), and `improvement_tasks`. Rust engine modules expose typed operations through Tauri IPC to React 19 UI views.

**Tech Stack:** Rust (`sqlx-sqlite`, `resvg`, `image`, `roxmltree`, `reqwest`, `wiremock`), Tauri v2, React 19, TypeScript, Tailwind CSS 4, Vitest.

**Spec:** `docs/superpowers/specs/2026-12-31-kanban-logos-scalable-pages-fact-review-design.md`

## Global Constraints
- Follow `AGENTS.md` invariants strictly: typed `EngineError`, zero `.unwrap()`/`.expect()` in non-test library code, secrets strictly in `Vault`, `resvg` + `bundled_fontdb()` + `sanitize_artwork_svg`, `.ow-*` UI classes, `role="alert"` error banners.
- Branch from `origin/main` (`fcffc09`) as `feat/kanban-logos-scalable-pages-fact-review`. Do NOT commit untracked `.wrangler/` or `scripts/`.
- Target `origin/main`'s `SanityConfig` (`project_id`, `dataset`, `api_version`, `document_type`, `publish_immediately`, `site_blog_url_prefix`, `api_base_url`).
- No AI attribution anywhere in commits, PRs, or files.

## Review Focus
1. **Migration & bundle backwards compatibility:** `0006` preserves all existing `articles` rows, upgrades existing `draft` rows with `"passed":false` in `fact_audit_json` to `human_review`, and `sync.rs` imports legacy bundles missing the new keys cleanly.
2. **SVG logo security & contrast fallback:** Untrusted `<script>` / external `<image>` in uploaded SVG logos are rejected/sanitized; single light-bg logo on a dark `Signature` cover renders inside a clean contrast backing pill without failing WebP encoding.
3. **Human Review automation boundary (Option A):** A due `scheduled_keywords` row with `hold_for_human_review = 1` still generates its article on schedule, lands in `ArticleStatus::HumanReview`, and is NOT auto-published by `SchedulerService::tick` even when `auto_publish_enabled == true`.
4. **Re-audit + Force Push:** `reaudit_article_facts` re-runs Stage 4 against edited markdown and promotes clean articles to `Ready`; `publish_article_with_options(..., force=false)` rejects failing articles while `force=true` publishes, sets `force_published = 1`, and writes a `"force_published"` revision.
5. **Token-authenticated CMS Schema Verification gate:** Wiremock tests verify Sanity, Payload, and WordPress schema checks (`verified`, `missing_schema` + non-empty setup snippet, `auth_error`) and confirm publishing to a scalable hub with a missing CMS schema fails cleanly before mutating remote CMS state.

---

## Ordered Steps
- [ ] **Step 0:** Branch setup & spec/plan commit
- [ ] **Step 1:** Migration `0006`, Core Models (`models.rs`), `db/products.rs` & `db/sync.rs`
- [ ] **Step 2:** Track 1 Engine — Fact Re-Audit, Human Review Transitions, Force Push & Scheduler
- [ ] **Step 3:** Track 2 Engine — Deterministic Brand Logo Compositing on Covers
- [ ] **Step 4:** Track 4 Engine — Scalable Landing Pages Hub, Multi-Prefix Improvements & CMS Schema Verification
- [ ] **Step 5:** Tauri IPC Commands, CLI Support & TypeScript IPC Layer
- [ ] **Step 6:** Frontend Tracks 1 & 2 — Business-Facts Review Popup, Editor Re-Audit/Force Push, and Brand Logo Upload
- [ ] **Step 7:** Frontend Tracks 3 & 4 — Planner Kanban View + Scalable Landing Pages Sidebar Hub + Full Verification
