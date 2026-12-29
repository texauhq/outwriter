export type UrlValidationResult =
  | { ok: true; url: string }
  | { ok: false; error: string };

/**
 * Normalizes and validates a user-entered website URL.
 * Strips accidental duplicate scheme prefixes (such as `https://https://`)
 * and rejects non-HTTP(S) protocols.
 */
export function normalizeWebsiteUrl(raw: string): UrlValidationResult {
  let value = raw.trim();
  if (!value) {
    return { ok: false, error: "Enter your website URL." };
  }

  // Strip accidental duplicate scheme prefix when pasting into a pre-filled field.
  value = value.replace(/^(https?:\/\/)+(https?:\/\/)/i, "$2");

  // Reject explicit non-HTTP(S) schemes before prepending https://.
  const schemeMatch = value.match(/^([a-zA-Z][a-zA-Z0-9+.-]*):/);
  if (
    schemeMatch &&
    schemeMatch[1].toLowerCase() !== "http" &&
    schemeMatch[1].toLowerCase() !== "https"
  ) {
    return {
      ok: false,
      error: "Website URL must use http:// or https://.",
    };
  }

  if (!/^https?:\/\//i.test(value)) {
    value = `https://${value}`;
  }

  let parsed: URL;
  try {
    parsed = new URL(value);
  } catch {
    return {
      ok: false,
      error: "Enter a valid website URL (for example https://example.com).",
    };
  }

  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return {
      ok: false,
      error: "Website URL must use http:// or https://.",
    };
  }

  const host = parsed.hostname.trim().toLowerCase();
  if (!host || (!host.includes(".") && host !== "localhost")) {
    return {
      ok: false,
      error: "Enter a valid domain name (for example https://example.com).",
    };
  }

  return { ok: true, url: parsed.toString().replace(/\/$/, "") };
}
