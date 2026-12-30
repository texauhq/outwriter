# OutWriter

OutWriter is a local-first content research, technical writing, brand-diagram rendering, and CMS publishing desktop app and CLI built in Rust and Tauri v2 for macOS, Windows, and Linux.

It runs directly against your existing local `claude`, `codex`, and `gemini` CLI subscriptions, stores all state in a local SQLite database with an encrypted secrets vault, and ships with zero SaaS accounts, credit meters, or telemetry.

## Downloads & Platform Support

[![Latest Release](https://img.shields.io/github/v/release/vicky002/outwriter?display_name=tag)](https://github.com/vicky002/outwriter/releases/latest)

These links always point to the [latest GitHub Release](https://github.com/vicky002/outwriter/releases/latest):

| Platform | Architecture / Installer | Direct Download |
| --- | --- | --- |
| macOS (Apple Silicon, M1-M4) | `aarch64` `.dmg` | [OutWriter-macos-aarch64.dmg](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-macos-aarch64.dmg) |
| macOS (Intel) | `x86_64` `.dmg` | [OutWriter-macos-x64.dmg](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-macos-x64.dmg) |
| Windows | `x64` Installer (`.exe`) | [OutWriter-windows-x64-setup.exe](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-windows-x64-setup.exe) |
| Windows | `x64` MSI (`.msi`) | [OutWriter-windows-x64.msi](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-windows-x64.msi) |
| Linux (Ubuntu / Debian) | `amd64` `.deb` | [OutWriter-linux-amd64.deb](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-linux-amd64.deb) |
| Linux (Ubuntu / Debian) | `arm64` `.deb` | [OutWriter-linux-arm64.deb](https://github.com/vicky002/outwriter/releases/latest/download/OutWriter-linux-arm64.deb) |
| Verification | Checksums | [SHA256SUMS.txt](https://github.com/vicky002/outwriter/releases/latest/download/SHA256SUMS.txt) |

On Ubuntu / Debian, install the `.deb` package (which also installs the `outwriter` CLI to `/usr/bin/outwriter`):

```bash
sudo apt install ./OutWriter-linux-amd64.deb   # or ./OutWriter-linux-arm64.deb
```

GitHub Actions (`.github/workflows/build.yml`) bumps the workspace version, tags a `v*` release when `feat:` or `fix:` commits merge to `main` (or on manual `v*` tags), builds these installers, attaches `SHA256SUMS.txt`, signed in-app updater manifests (`latest.json`), and GitHub Sigstore SLSA build provenance attestations, and publishes them to **GitHub Releases**.

See [`docs/release-signing.md`](docs/release-signing.md) for checksum/attestation verification commands and instructions for adding Apple Developer ID and Windows Authenticode certificates.

> **Testing status:** OutWriter has been tested on macOS. Windows and Linux `.deb` installers are built and packaged automatically in GitHub Actions CI; feedback and bug reports from Windows and Linux users are welcome.

## What OutWriter Does

1. **Business Knowledge Crawl & Fact Ledger**: Crawls your product website, documentation, and pasted notes into atomic claims across nine categories (`products_services`, `offer_prices`, `how_we_work`, `policies_terms`, `credentials_proof`, `service_area`, `customers_say`, `founder`, `stories`) indexed in SQLite FTS5.
2. **GSC-Grounded Keyword Research & Content Calendar**: Connects directly to Google Search Console via Service Account JSON or OAuth 2.0 (with optional `composio` CLI support), grounds keyword planning in real 28-day query impressions and rankings, and schedules daily or weekly slots per product workspace.
3. **Website-to-`DESIGN.md` Brand Visual Engine**: Crawls your live site's HTML and CSS stylesheets into an editable `DESIGN.md` specification and machine-readable color/surface tokens (`BrandDesignTokens`). Every article renders a `2400x1260` WebP cover plus two `1600x900` WebP inline diagrams (`process_steps`, `architecture_hub`, `comparison_bars`, `metric_table`) via `resvg` using bundled SIL OFL fonts so covers and charts match your website's palette and contrast rules.
4. **Cross-Model Fact Audit & `no-ai-slop` Gate**: Runs a 6-stage pipeline (SERP research, grounded outline, practitioner draft + chart specs, cross-model fact audit against enabled Business Knowledge facts, deterministic 14-check 100-point SEO scorer, and deterministic `no-ai-slop` linter). Articles with unresolved factual contradictions or banned AI phrases are held from auto-publishing.
5. **GSC Content Improvements & 3-Engine AI Citations**: Detects striking-distance, low-CTR, and decaying URLs from Search Console for side-by-side Markdown rewrites, and tests whether Claude, Codex, and Gemini cite your product for buyer-intent questions.
6. **Native Multi-CMS Publishing**: Pushes finished articles and WebP visuals directly to **Payload CMS**, **Sanity CMS**, **WordPress**, **Outrank-compatible Bearer + HMAC-SHA256 Webhooks**, or **Local Markdown + YAML frontmatter**.
7. **Headless CLI & MCP Server**: Ships a standalone `outwriter` binary (plus `outwriter mcp` JSON-RPC 2.0 stdio server) sharing the same SQLite database and encrypted vault as the desktop app.

## Workspace Layout

- `crates/outwriter-engine`: Core Rust library (SQLite migrations, AES-256-GCM / OS Keychain vault, website crawler, `DESIGN.md` extractor, `resvg` visual engine, 6-stage article pipeline, GSC sync, AI citations, background scheduler, and CMS publishers).
- `crates/outwriter-cli`: Headless `outwriter` CLI and stdio MCP server (`outwriter mcp`).
- `apps/desktop`: Tauri v2 host (`src-tauri`) and React 19 + Tailwind CSS 4 + TipTap WYSIWYG desktop interface (`ui`).
- `docs/cms-integrations.md`: Setup guide for Payload CMS, Sanity CMS, Outrank Webhooks, WordPress, and Local Markdown.

## Prerequisites

- **Rust** stable toolchain (`1.85+`, Rust 2024 edition)
- **Node.js** `22+` and **pnpm** `9+`
- At least one authenticated local AI CLI in `PATH` **or** a local OpenAI-compatible model server:
  - Claude Code (`claude`)
  - OpenAI Codex CLI (`codex`)
  - Gemini CLI (`gemini`)
  - Local open-weight model server (Ollama at `http://127.0.0.1:11434/v1`, LM Studio at `http://127.0.0.1:1234/v1`, or `llama.cpp`; configure and auto-detect models under **Integrations & Doctor -> AI Model & Local Model Selection**)

## Quickstart

### 1. Build and Test

```bash
# Frontend typecheck, Vitest suite, and Vite production bundle
cd apps/desktop
pnpm install
pnpm typecheck
pnpm test --run
pnpm build
cd ../..

# Rust Clippy and workspace tests
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

### 2. Run the Desktop App or CLI

```bash
# Build CLI sidecar and launch the desktop app
cargo build -p outwriter-cli -p outwriter-desktop
mkdir -p apps/desktop/src-tauri/binaries
# Copy target/debug/outwriter to apps/desktop/src-tauri/binaries/outwriter-<target-triple>
./target/debug/outwriter-desktop
```

Or install and use the CLI directly:

```bash
cp target/debug/outwriter ~/.local/bin/outwriter

# Verify local CLI provider readiness
outwriter doctor --probe

# Create a product workspace and extract its DESIGN.md visual system from the live website
outwriter products create --name "Acme API" --website-url "https://acme.example"
outwriter products sync-design <PRODUCT_ID>
outwriter knowledge reread-website --product-id <PRODUCT_ID>
```

## Set Up With an AI Coding Agent

Copy and paste the prompt below into Claude Code, Codex CLI, Gemini CLI, or Cursor inside your cloned `OutWriter` directory to verify prerequisites, build the desktop app, ingest your site, extract `DESIGN.md`, and wire your CMS:

```text
Help me set up OutWriter locally from this repository. Follow these steps in order, verifying each step before moving on:

1. Check prerequisites:
   - Verify `rustc` (1.85+), `node` (22+), `pnpm` (9+), and at least one authenticated local AI CLI (`claude`, `codex`, or `gemini`) OR a local OpenAI-compatible model server (Ollama at `http://127.0.0.1:11434/v1` or LM Studio at `http://127.0.0.1:1234/v1`) are available.
   - Ask me which local AI CLIs or local model server I want to use (and note that in the desktop UI I can click `Detect Models` under Integrations & Doctor -> AI Model & Local Model Selection).
   - Tell me clearly: Claude cannot generate raster images natively. OutWriter's built-in `DESIGN.md` vector SVG covers and inline diagrams work with every model (including Claude and local models), while raster AI-generated imagery requires ChatGPT / OpenAI (`gpt-image-1`) or Google Antigravity / Gemini (Imagen / Nano Banana).

2. Build and verify OutWriter:
   - Run `cd apps/desktop && pnpm install && pnpm typecheck && pnpm test --run && pnpm build`.
   - Run `cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` from the repo root.
   - Build the release CLI sidecar (`cargo build --release -p outwriter-cli`), copy it to `apps/desktop/src-tauri/binaries/outwriter-<target-triple>`, and install `outwriter` to my user `PATH` (or build the desktop bundle via `pnpm tauri build`).

3. Set up my first product workspace:
   - Ask me for:
     - My product name and live website URL
     - Target country and language
     - Optional: Google Search Console property (`sc-domain:example.com` or `https://example.com`) plus a Service Account JSON key (or OAuth 2.0 credentials)
     - Which CMS I want to publish to (Payload CMS, Sanity CMS, WordPress, Outrank-compatible webhook, or Local Markdown)
   - Run:
     - `outwriter doctor --probe`
     - `outwriter products create --name "<NAME>" --website-url "<URL>"`
     - `outwriter products sync-design <PRODUCT_ID>` to crawl my site's CSS and generate `DESIGN.md`
     - `outwriter knowledge reread-website --product-id <PRODUCT_ID>` to extract atomic Business Knowledge facts
   - If I provided GSC credentials, configure `outwriter gsc connect --product-id <PRODUCT_ID> --property-url "<PROPERTY>" --auth-mode service_account --credentials-json "<JSON>"` and run `outwriter gsc sync --product-id <PRODUCT_ID>`.
   - Configure my chosen CMS target with `outwriter integrations upsert` (see `docs/cms-integrations.md`).

4. Optional MCP setup:
   - Show me the `outwriter mcp` JSON config snippet for my coding agent so it can inspect Business Knowledge, score drafts, and publish articles directly.

5. Report what was built, the product ID, the path to `DESIGN.md`, and how to launch the desktop app.
```

Repository conventions and architecture invariants for coding agents live in [`AGENTS.md`](AGENTS.md).

### MCP Server (`outwriter mcp`)

Expose OutWriter's knowledge search, SEO scorer, slop linter, and CMS publisher as MCP tools over stdio:

```json
{
  "mcpServers": {
    "outwriter": {
      "command": "outwriter",
      "args": ["mcp"]
    }
  }
}
```

## Keeping Blog Covers and Diagrams Matched to Your Website (`DESIGN.md`)

OutWriter never uses generic stock photography or clip-art. For each product workspace:

1. Open **Articles & Settings -> Publishing & Style** and click **Extract DESIGN.md from Website** (or run `outwriter products sync-design <PRODUCT_ID>`).
2. OutWriter fetches your homepage and linked CSS stylesheets, detects dark vs. light canvas luminance, surface colors, grid/dot textures, accent hexes, and font stacks, and writes a complete `DESIGN.md` specification (also saved on disk at `<data-dir>/designs/<product-slug>/DESIGN.md`).
3. You can edit any rule or hex token inside `DESIGN.md`. Every cover (`2400x1260`) and inline diagram (`1600x900`) reads those tokens during generation and regeneration.

### Image Generation (Claude vs. ChatGPT / Google Antigravity)

- **Built-in Vector Covers & Diagrams (Default)**: OutWriter renders `2400x1260` covers and `1600x900` charts from SVG using `DESIGN.md` tokens and bundled fonts. Because SVG is vector code, this works with **Claude, Codex, Gemini, and local Ollama / LM Studio models** at zero extra API cost.
- **Raster AI Images**: **Claude cannot generate raster images natively.** If you want AI-generated raster or photorealistic imagery instead of vector SVG artwork, use **ChatGPT / OpenAI (`gpt-image-1`)** or **Google Antigravity / Gemini (Imagen / Nano Banana)**.

## CMS Integrations (Payload CMS, Sanity CMS, Webhook, WordPress, Markdown)

OutWriter includes five built-in publishers under **Integrations & Doctor** (and `outwriter integrations upsert`):

- **Payload CMS (`payload`)**: Uploads the WebP cover and inline diagrams directly to Payload's `/api/<media_collection>` endpoint as `multipart/form-data`, rewrites inline diagram URLs in Markdown and HTML, and creates or updates posts by `slug` on `/api/<collection>`. No separate S3 bucket is required.
- **Sanity CMS (`sanity`)**: Uploads the WebP cover and inline diagrams directly to Sanity's Assets API (`/v2024-01-01/assets/images/<dataset>`), rewrites inline diagram URLs to `https://cdn.sanity.io/images/...`, and upserts the document via `createOrReplace` on `/v2024-01-01/data/mutate/<dataset>`. No separate S3 bucket is required.
- **Outrank Bearer Webhook (`outrank_webhook`)**: Sends wire-compatible `Authorization: Bearer <token>` + `X-Outrank-Signature` (`HMAC-SHA256`) JSON payloads (`publish_articles` / `update_article`) to any custom Next.js, Payload, or Sanity webhook endpoint. Requires an S3 or Cloudflare R2 bucket in **Settings -> Asset Storage** so remote webhook receivers can fetch public `https://` image URLs.
- **WordPress REST API (`wordpress`)**: Uploads media via `/wp-json/wp/v2/media` using an Application Password and creates or updates posts via `/wp-json/wp/v2/posts`.
- **Local Markdown (`local_markdown`)**: Writes `<slug>.md` with YAML frontmatter plus local `.webp` assets to any local folder (such as an Astro, Next.js MDX, Hugo, or Git-backed blog directory).

See [`docs/cms-integrations.md`](docs/cms-integrations.md) for step-by-step Payload CMS and Sanity CMS configuration and copy-pasteable schema mappings.

## Data Storage & Security

- **macOS data directory**: `~/Library/Application Support/com.outwriter.app/`
- **Windows data directory**: `%LOCALAPPDATA%\OutWriter\`
- **Linux data directory**: `${XDG_DATA_HOME:-~/.local/share}/outwriter/`
- Override anytime with `OUTWRITER_DATA_DIR=/path/to/dir`.
- API keys and tokens are never stored in SQLite `config_json`; they live in `secrets.vault` (AES-256-GCM encrypted with `0600` key permissions) or your OS Keychain / Credential Manager.

## License

Released under the [MIT License](LICENSE).
