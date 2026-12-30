# OutWriter Agent Guide

OutWriter is a local-first Rust + Tauri v2 desktop app, CLI, and stdio MCP server for content research, brand diagram generation, and CMS publishing.

## Architecture

- `crates/outwriter-engine`: Core Rust library (SQLite + FTS5, encrypted `Vault`, website crawler, `DESIGN.md` visual extractor, `resvg` WebP renderer, 6-stage article pipeline, GSC client, AI citations, background scheduler, CMS publishers).
- `crates/outwriter-cli`: Standalone `outwriter` CLI binary and `outwriter mcp` JSON-RPC 2.0 stdio server sharing the same SQLite database and vault as the desktop app.
- `apps/desktop`: Tauri v2 host (`src-tauri`) and React 19 + Tailwind CSS 4 + TipTap WYSIWYG frontend (`ui`).

## Non-Obvious Invariants

- **Error handling**: Return typed `EngineError` variants in `crates/outwriter-engine` and surface errors in `role="alert"` banners in the UI. Keep `.unwrap()` and `.expect()` out of non-test library code.
- **Secrets isolation**: Store API keys, CMS tokens, GSC JSON credentials, and S3 keys strictly in `Vault` (`secrets.vault` or OS Keychain). Persist only a `secret_ref` key name in SQLite `config_json` and `.outwriter.json` bundles.
- **Deterministic SVG rendering**: Render all covers (`2400x1260` WebP) and inline diagrams (`1600x900` WebP) through `resvg` using only the embedded SIL OFL fonts in `crates/outwriter-engine/assets/fonts/` (`bundled_fontdb()`). Sanitize untrusted SVG with `sanitize_artwork_svg` first.
- **Inline TipTap assets**: `ArticleEditorView.tsx` maps `./assets/*.webp` references to `data:image/webp;base64,...` via `read_local_asset_data_url` and `data-asset-src` so base64 strings never enter `content_markdown`.
- **SQLite migrations**: Add schema files under `crates/outwriter-engine/migrations/`; `crates/outwriter-engine/build.rs` embeds them into `embedded_migrator()` (via `sqlx-core` + `sqlx-sqlite`) and emits `cargo:rerun-if-changed` directives.
- **Tauri sidecar binary**: Before `tauri build`, compile `outwriter-cli` and copy `target/<triple>/release/outwriter` (or `.exe`) to `apps/desktop/src-tauri/binaries/outwriter-<target-triple>`.
- **GSC auth default**: Google Search Console connects directly via `service_account` JSON or `oauth` refresh token (`composio` is optional).
- **Model routing & local models**: `machine_settings.model_config_json` (`MachineModelConfig`) stores primary provider preference, per-CLI `--model` overrides, and OpenAI-compatible local model server settings (`CliKind::LocalModel`). Keep `CliKind::ALL` at 3 items (`Claude`, `Codex`, `Gemini`) for `ProviderDoctor`.
- **UI primitives**: Use `.ow-select`, `.ow-input`, `.ow-textarea`, and `.ow-btn-*` classes in `apps/desktop/ui/src/styles.css` for consistent sizing and focus states across macOS WKWebView and Windows WebView2.

## Verification

Run from the repository root after edits:

```bash
cd apps/desktop && pnpm typecheck && pnpm test --run && pnpm build
cd ../.. && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

## Reference Docs

- First-time user onboarding prompt: `README.md` ("Set Up With an AI Coding Agent")
- Payload CMS, Sanity CMS, Webhook, WordPress, and Markdown setup: `docs/cms-integrations.md`
- Contribution and security rules: `CONTRIBUTING.md`, `SECURITY.md`
