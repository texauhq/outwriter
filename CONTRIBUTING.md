# Contributing to OutWriter

Thanks for contributing to OutWriter.

## Local Setup

1. Install Rust (`1.85+`), Node.js (`22+`), and `pnpm` (`9+`).
2. Install UI dependencies and run checks:
   ```bash
   cd apps/desktop
   pnpm install
   pnpm typecheck
   pnpm test --run
   pnpm build
   ```
3. Run Rust linter and tests from the workspace root:
   ```bash
   cargo clippy --workspace --all-targets -- -D warnings
   cargo test --workspace
   ```

## Code Standards

- **Zero `.unwrap()` / `.expect()` in library production code**: Return typed `EngineError` variants in `crates/outwriter-engine` and surface errors in `role="alert"` banners in the UI.
- **Encrypted secrets only**: Never store raw API keys, Bearer tokens, or S3 credentials in SQLite columns or `.outwriter.json` workspace bundles. Store secret values in `Vault` and persist only a `secret_ref` key name.
- **Deterministic cross-platform SVG rendering**: All bundled visual layouts must render identically on macOS and Windows using `resvg` and the embedded SIL Open Font License fonts in `crates/outwriter-engine/assets/fonts/`. Never load host system fonts in `bundled_fontdb()`.
- **SSRF & SVG sanitization**: Validate external webhook and asset URLs before network requests, and run all untrusted or LLM-generated SVG fragments through `sanitize_artwork_svg`.
- **Tests required**: Add unit or integration tests (`wiremock` for HTTP publishers/providers, Vitest + Testing Library for React views) for every bug fix or new capability.
