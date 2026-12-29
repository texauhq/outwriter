# Security Policy

## Architecture Guarantees

- **Local-only database & encrypted vault**: OutWriter stores workspace records in local SQLite and encrypts API keys, webhook secrets, CMS tokens, and S3 credentials using AES-256-GCM (`secrets.vault` with `0600` key file permissions on Unix) or the host OS Keychain / Credential Manager.
- **Sanitized SVG & HTML pipelines**: LLM-generated SVG artwork is parsed with `roxmltree`, stripped to an explicit geometric tag/attribute allowlist (`<script>`, `<foreignObject>`, `<image>`, event handlers, and external `href`s are rejected), and verified with `usvg` before rasterization. Compiled article HTML is sanitized with `ammonia`.
- **Authenticated endpoint & SSRF validation**: Remote webhook, CMS, and asset download URLs require `https://` (allowing `http://` only on loopback for local development and tests) and block link-local/metadata IP ranges where public asset validation applies.

## Reporting a Vulnerability

Do not open a public GitHub issue for security vulnerabilities. Report suspected vulnerabilities privately to the repository maintainers via GitHub Security Advisories ("Report a vulnerability" in the Security tab) with reproduction steps and affected file paths.
