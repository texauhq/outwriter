# Release Signing and Verification

GitHub Actions (`.github/workflows/build.yml`) bumps the workspace version and tags a `v*` release when `feat:` or `fix:` commits merge to `main` (or on manual `v*` tags), then builds macOS (`aarch64` and `x86_64` `.dmg`), Windows (`x64` `.msi` and `-setup.exe`), and Linux (`amd64` and `arm64` `.deb`) installers and attaches them to GitHub Releases.

## What Is Included Out of the Box

Every release automatically includes:

- **GitHub Sigstore SLSA build provenance attestations** (`actions/attest-build-provenance@v2`) for every `.dmg`, `.msi`, `.exe`, `.deb`, and `SHA256SUMS.txt`.
- **`SHA256SUMS.txt`** containing SHA-256 checksums for every release file.
- **macOS ad-hoc signing (`-`)** when Apple Developer ID secrets are not configured.

## Verifying a Downloaded Installer

Verify build provenance with the GitHub CLI:

```bash
gh attestation verify OutWriter-macos-aarch64.dmg -R vicky002/outwriter
```

Verify file integrity against `SHA256SUMS.txt`:

```bash
# macOS
shasum -a 256 -c SHA256SUMS.txt --ignore-missing

# Linux
sha256sum -c SHA256SUMS.txt --ignore-missing
```

## Enabling Full Apple Developer ID Signing and Notarization

Without Apple Developer ID secrets, macOS builds use ad-hoc signing, so first-time users must right-click `OutWriter.app` and select **Open** (or run `xattr -cr /Applications/OutWriter.app`).

To enable full Developer ID signing and Apple notarization in CI, add these repository secrets on `vicky002/outwriter`:

```bash
# Base64-encoded Developer ID Application .p12 certificate
base64 -i DeveloperIDApplication.p12 | pbcopy
gh secret set APPLE_CERTIFICATE --repo vicky002/outwriter

gh secret set APPLE_CERTIFICATE_PASSWORD --repo vicky002/outwriter
gh secret set APPLE_SIGNING_IDENTITY --repo vicky002/outwriter --body "Developer ID Application: Your Name (TEAMID)"

# Apple ID notarization credentials (use an App-Specific Password from appleid.apple.com)
gh secret set APPLE_ID --repo vicky002/outwriter --body "you@example.com"
gh secret set APPLE_PASSWORD --repo vicky002/outwriter
gh secret set APPLE_TEAM_ID --repo vicky002/outwriter --body "TEAMID"
```

Alternatively, instead of `APPLE_ID`, `APPLE_PASSWORD`, and `APPLE_TEAM_ID`, you can configure App Store Connect API keys via `APPLE_API_KEY`, `APPLE_API_ISSUER`, and `APPLE_API_KEY_PATH`.

## Enabling Windows Authenticode Signing

Without Windows signing secrets, Windows `.msi` and `.exe` installers are unsigned and trigger a SmartScreen warning on first run.

Option A (PFX certificate):

```bash
base64 -i codesign.pfx | pbcopy
gh secret set WINDOWS_CERTIFICATE --repo vicky002/outwriter
gh secret set WINDOWS_CERTIFICATE_PASSWORD --repo vicky002/outwriter
# Optional custom timestamp server (defaults to http://timestamp.digicert.com)
gh secret set WINDOWS_TIMESTAMP_URL --repo vicky002/outwriter --body "http://timestamp.digicert.com"
```

Option B (custom `signCommand`, such as Azure Trusted Signing):

```bash
gh secret set WINDOWS_SIGN_COMMAND --repo vicky002/outwriter
```

## Signed In-App Auto-Updates (`tauri-plugin-updater`)

OutWriter checks `https://github.com/vicky002/outwriter/releases/latest/download/latest.json` on startup and via **Integrations & Doctor -> Check for Updates**. Update archives are signed with Minisign Ed25519 (`TAURI_SIGNING_PRIVATE_KEY`) and verified against the public key in `apps/desktop/src-tauri/tauri.conf.json` before installation.

To rotate or configure updater signing:

```bash
pnpm tauri signer generate -w ~/.tauri/outwriter.key
gh secret set TAURI_SIGNING_PRIVATE_KEY --repo vicky002/outwriter < ~/.tauri/outwriter.key
```
