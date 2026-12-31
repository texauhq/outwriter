import React, { useEffect, useRef, useState } from "react";
import { EditorContent, useEditor } from "@tiptap/react";
import StarterKit from "@tiptap/starter-kit";
import Link from "@tiptap/extension-link";
import Image from "@tiptap/extension-image";
import Placeholder from "@tiptap/extension-placeholder";
import Table from "@tiptap/extension-table";
import TableRow from "@tiptap/extension-table-row";
import TableHeader from "@tiptap/extension-table-header";
import TableCell from "@tiptap/extension-table-cell";
import {
  AlertTriangle,
  ArrowLeft,
  CheckCircle2,
  Code2,
  Eye,
  Image as ImageIcon,
  RefreshCw,
  Save,
  Send,
  ShieldCheck,
} from "lucide-react";
import {
  Article,
  FactAuditReport,
  Product,
  SeoScoreReport,
  SlopLintReport,
  formatError,
  ipc,
  parseFactAuditFailClosed,
  parseSlopLintFailClosed,
} from "../lib/ipc";
import BusinessFactsReviewModal from "../components/BusinessFactsReviewModal";

interface ArticleEditorViewProps {
  product: Product;
  articleId: string;
  onBack: () => void;
}

const COVER_STYLES: { id: string; label: string }[] = [
  { id: "signature", label: "Signature" },
  { id: "sketch_cover", label: "Sketch" },
  { id: "editorial_collage", label: "Editorial Collage" },
  { id: "blueprint", label: "Blueprint" },
];

const AssetAwareImage = Image.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      "data-asset-src": {
        default: null,
        parseHTML: (element: HTMLElement) =>
          element.getAttribute("data-asset-src"),
        renderHTML: (attributes: Record<string, unknown>) => {
          const val = attributes["data-asset-src"];
          if (!val) return {};
          return { "data-asset-src": String(val) };
        },
      },
    };
  },
});

export function normalizeCoverStyleId(raw?: string | null): string {
  const trimmed = (raw ?? "").trim().toLowerCase();
  if (trimmed === "sketch" || trimmed === "sketch_cover") return "sketch_cover";
  if (trimmed === "editorial_collage") return "editorial_collage";
  if (trimmed === "blueprint") return "blueprint";
  return "signature";
}

function inferCoverStyleFromArticle(
  loaded: Article,
  productFeaturedStyle?: string | null
): string {
  const imgUrl = (loaded.image_url ?? "").toLowerCase();
  const match = imgUrl.match(
    /-(signature|sketch_cover|sketch|editorial_collage|blueprint)-cover\.(?:webp|png)/
  );
  if (match) {
    return normalizeCoverStyleId(match[1]);
  }
  return normalizeCoverStyleId(productFeaturedStyle);
}

function isPreviewableCoverImageUrl(url?: string | null): url is string {
  if (!url) return false;
  const trimmed = url.trim().toLowerCase();
  return trimmed.startsWith("https://") || trimmed.startsWith("data:image/");
}

// Lightweight deterministic GFM Markdown <-> HTML converters for TipTap WYSIWYG sync
export function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function isSafeMarkdownUrl(url: string): boolean {
  const trimmed = url.trim();
  if (!trimmed) return false;
  const lower = trimmed.toLowerCase();
  if (
    lower.startsWith("https://") ||
    lower.startsWith("http://") ||
    lower.startsWith("data:image/")
  ) {
    return true;
  }
  if (
    (trimmed.startsWith("/") && !trimmed.startsWith("//")) ||
    trimmed.startsWith("./") ||
    trimmed.startsWith("#")
  ) {
    return true;
  }
  return false;
}

function formatInlineMarkdown(
  line: string,
  assetUrlMap?: Record<string, string>
): string {
  const escaped = escapeHtml(line);
  const codeTokens: string[] = [];
  const withProtectedCode = escaped.replace(
    /`([^`]+)`/g,
    (_match, codeText: string) => {
      const idx = codeTokens.length;
      codeTokens.push(`<code>${codeText}</code>`);
      return `\u0000CODE_${idx}\u0000`;
    }
  );

  const formatted = withProtectedCode
    .replace(
      /!\[([^\]]*)\]\(([^)]+)\)/g,
      (_match, alt: string, src: string) => {
        const trimmedSrc = src.trim();
        const unescapedSrc = trimmedSrc
          .replace(/&amp;/g, "&")
          .replace(/&quot;/g, '"');
        const resolvedDataUrl =
          assetUrlMap?.[unescapedSrc] ?? assetUrlMap?.[trimmedSrc];
        if (resolvedDataUrl && isSafeMarkdownUrl(resolvedDataUrl)) {
          return `<img src="${resolvedDataUrl}" data-asset-src="${trimmedSrc}" alt="${alt}" />`;
        }
        if (!isSafeMarkdownUrl(trimmedSrc)) {
          return alt;
        }
        return `<img src="${trimmedSrc}" alt="${alt}" />`;
      }
    )
    .replace(
      /\[([^\]]+)\]\(([^)]+)\)/g,
      (_match, label: string, href: string) => {
        if (!isSafeMarkdownUrl(href)) {
          return label;
        }
        return `<a href="${href.trim()}">${label}</a>`;
      }
    )
    .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
    .replace(/\*([^*]+)\*/g, "<em>$1</em>");

  return formatted.replace(
    /\u0000CODE_(\d+)\u0000/g,
    (_match, idxStr: string) => codeTokens[Number(idxStr)] ?? ""
  );
}

export function markdownToHtml(
  md: string,
  assetUrlMap?: Record<string, string>
): string {
  const lines = md.split(/\r?\n/);
  const html: string[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];

    if (!line.trim()) {
      i += 1;
      continue;
    }

    // Fenced code block (with optional language identifier)
    const fenceMatch = line.trim().match(/^```([^\s`]*)\s*$/);
    if (fenceMatch) {
      const lang = fenceMatch[1]?.trim() ?? "";
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        codeLines.push(escapeHtml(lines[i]));
        i += 1;
      }
      if (i < lines.length) {
        i += 1;
      }
      const classAttr = lang ? ` class="language-${escapeHtml(lang)}"` : "";
      html.push(`<pre><code${classAttr}>${codeLines.join("\n")}</code></pre>`);
      continue;
    }

    // GFM Table
    if (
      line.includes("|") &&
      i + 1 < lines.length &&
      /^\s*\|?[\s:-]+\|[\s|:-]*$/.test(lines[i + 1])
    ) {
      const parseCells = (row: string) =>
        row
          .trim()
          .replace(/^\||\|$/g, "")
          .split("|")
          .map((c) => formatInlineMarkdown(c.trim(), assetUrlMap));

      const headers = parseCells(line);
      i += 2;
      const bodyRows: string[][] = [];
      while (i < lines.length && lines[i].includes("|") && lines[i].trim()) {
        bodyRows.push(parseCells(lines[i]));
        i += 1;
      }
      const thead = `<tr>${headers.map((h) => `<th>${h}</th>`).join("")}</tr>`;
      const tbody = bodyRows
        .map((r) => `<tr>${r.map((c) => `<td>${c}</td>`).join("")}</tr>`)
        .join("");
      html.push(`<table><thead>${thead}</thead><tbody>${tbody}</tbody></table>`);
      continue;
    }

    // Headings H1..H6
    const headingMatch = line.match(/^\s*(#{1,6})\s+(.+)$/);
    if (headingMatch) {
      const level = headingMatch[1].length;
      html.push(
        `<h${level}>${formatInlineMarkdown(headingMatch[2].trim(), assetUrlMap)}</h${level}>`
      );
      i += 1;
      continue;
    }

    // Blockquotes
    if (/^\s*>\s?/.test(line)) {
      const quoteLines: string[] = [];
      while (i < lines.length && /^\s*>\s?/.test(lines[i])) {
        quoteLines.push(lines[i].replace(/^\s*>\s?/, ""));
        i += 1;
      }
      const paragraphs = quoteLines
        .join("\n")
        .split(/\n{2,}/)
        .map((p) => p.trim())
        .filter(Boolean)
        .map(
          (p) =>
            `<p>${p
              .split("\n")
              .map((ln) => formatInlineMarkdown(ln, assetUrlMap))
              .join("<br />")}</p>`
        );
      html.push(
        `<blockquote>${paragraphs.length > 0 ? paragraphs.join("") : "<p></p>"}</blockquote>`
      );
      continue;
    }

    // Ordered list
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(
          `<li>${formatInlineMarkdown(lines[i].replace(/^\s*\d+\.\s+/, ""), assetUrlMap)}</li>`
        );
        i += 1;
      }
      html.push(`<ol>${items.join("")}</ol>`);
      continue;
    }

    // Unordered list
    if (/^\s*[-*]\s+/.test(line)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*[-*]\s+/.test(lines[i])) {
        items.push(
          `<li>${formatInlineMarkdown(lines[i].replace(/^\s*[-*]\s+/, ""), assetUrlMap)}</li>`
        );
        i += 1;
      }
      html.push(`<ul>${items.join("")}</ul>`);
      continue;
    }

    // Paragraph
    html.push(`<p>${formatInlineMarkdown(line, assetUrlMap)}</p>`);
    i += 1;
  }

  return html.join("");
}

function serializeInlineDom(
  node: Node,
  reverseAssetUrlMap?: Record<string, string>
): string {
  if (node.nodeType === Node.TEXT_NODE) {
    return node.textContent ?? "";
  }
  if (node.nodeType !== Node.ELEMENT_NODE) return "";
  const el = node as HTMLElement;
  const tag = el.tagName.toLowerCase();
  if (tag === "br") return "\n";
  const inner = Array.from(el.childNodes)
    .map((child) => serializeInlineDom(child, reverseAssetUrlMap))
    .join("");

  if (tag === "strong" || tag === "b") return `**${inner}**`;
  if (tag === "em" || tag === "i") return `*${inner}*`;
  if (tag === "code") return `\`${inner}\``;
  if (tag === "a") {
    const href = (el.getAttribute("href") ?? "").trim();
    if (!isSafeMarkdownUrl(href)) return inner;
    return `[${inner}](${href})`;
  }
  if (tag === "img") {
    const originalAssetSrc = (el.getAttribute("data-asset-src") ?? "").trim();
    const domSrc = (el.getAttribute("src") ?? "").trim();
    const effectiveSrc =
      originalAssetSrc || reverseAssetUrlMap?.[domSrc] || domSrc;
    const alt = el.getAttribute("alt") ?? "";
    if (!isSafeMarkdownUrl(effectiveSrc)) return alt;
    return `![${alt}](${effectiveSrc})`;
  }
  return inner;
}

export function htmlToMarkdown(
  html: string,
  reverseAssetUrlMap?: Record<string, string>
): string {
  const parser = new DOMParser();
  const doc = parser.parseFromString(html, "text/html");
  const blocks: string[] = [];

  for (const child of Array.from(doc.body.children)) {
    const tag = child.tagName.toLowerCase();
    if (/^h[1-6]$/.test(tag)) {
      const level = Number(tag[1]);
      blocks.push(
        `${"#".repeat(level)} ${serializeInlineDom(child, reverseAssetUrlMap).trim()}`
      );
    } else if (tag === "p") {
      const txt = serializeInlineDom(child, reverseAssetUrlMap).trim();
      if (txt) blocks.push(txt);
    } else if (tag === "ul") {
      const items = Array.from(child.querySelectorAll(":scope > li")).map(
        (li) => `- ${serializeInlineDom(li, reverseAssetUrlMap).trim()}`
      );
      blocks.push(items.join("\n"));
    } else if (tag === "ol") {
      const items = Array.from(child.querySelectorAll(":scope > li")).map(
        (li, idx) =>
          `${idx + 1}. ${serializeInlineDom(li, reverseAssetUrlMap).trim()}`
      );
      blocks.push(items.join("\n"));
    } else if (tag === "pre") {
      const codeEl = child.querySelector("code");
      const classAttr =
        codeEl?.getAttribute("class") ?? child.getAttribute("class") ?? "";
      const langMatch = classAttr.match(/\blanguage-([^\s]+)/);
      const lang = langMatch ? langMatch[1] : "";
      const rawCode = ((codeEl ?? child).textContent ?? "").replace(/\n$/, "");
      blocks.push(`\`\`\`${lang}\n${rawCode}\n\`\`\``);
    } else if (tag === "blockquote") {
      const ps = Array.from(child.querySelectorAll(":scope > p"));
      const rawQuote =
        ps.length > 0
          ? ps
              .map((p) => serializeInlineDom(p, reverseAssetUrlMap).trim())
              .filter(Boolean)
              .join("\n\n")
          : serializeInlineDom(child, reverseAssetUrlMap).trim();
      const quoted = rawQuote
        .split("\n")
        .map((ln) => (ln.trim() ? `> ${ln}` : ">"))
        .join("\n");
      if (quoted) blocks.push(quoted);
    } else if (tag === "table") {
      const rows = Array.from(child.querySelectorAll("tr")).map((tr) =>
        Array.from(tr.querySelectorAll("th, td")).map((cell) =>
          serializeInlineDom(cell, reverseAssetUrlMap).trim()
        )
      );
      if (rows.length > 0) {
        const header = `| ${rows[0].join(" | ")} |`;
        const sep = `| ${rows[0].map(() => "---").join(" | ")} |`;
        const rest = rows.slice(1).map((r) => `| ${r.join(" | ")} |`);
        blocks.push([header, sep, ...rest].join("\n"));
      }
    } else {
      const txt = serializeInlineDom(child, reverseAssetUrlMap).trim();
      if (txt) blocks.push(txt);
    }
  }

  return blocks.join("\n\n");
}

export default function ArticleEditorView({
  product,
  articleId,
  onBack,
}: ArticleEditorViewProps): React.ReactElement {
  const [article, setArticle] = useState<Article | null>(null);
  const [editorMode, setEditorMode] = useState<"tiptap" | "markdown">("tiptap");

  const [title, setTitle] = useState<string>("");
  const [slug, setSlug] = useState<string>("");
  const [metaDescription, setMetaDescription] = useState<string>("");
  const [imageAlt, setImageAlt] = useState<string>("");
  const [contentMarkdown, setContentMarkdown] = useState<string>("");
  const [coverStyle, setCoverStyle] = useState<string>(() =>
    normalizeCoverStyleId(product.featured_image_style)
  );

  const [scoreReport, setScoreReport] = useState<SeoScoreReport | null>(null);
  const [slopReport, setSlopReport] = useState<SlopLintReport | null>(null);
  const [factReport, setFactReport] = useState<FactAuditReport>({
    passed: true,
    violations: [],
  });
  const [toast, setToast] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [saving, setSaving] = useState<boolean>(false);
  const [reauditing, setReauditing] = useState<boolean>(false);
  const [showFactModal, setShowFactModal] = useState<boolean>(false);
  const [localCoverDataUrl, setLocalCoverDataUrl] = useState<string | null>(
    null
  );
  const [inlineDiagrams, setInlineDiagrams] = useState<
    { alt: string; ref: string; src: string }[]
  >([]);

  const syncingFromCodeRef = useRef<boolean>(false);
  const syncedArticleIdRef = useRef<string | null>(null);
  const lastScoredArticleIdRef = useRef<string | null>(null);
  const inlineAssetMapRef = useRef<Record<string, string>>({});
  const reverseInlineAssetMapRef = useRef<Record<string, string>>({});

  const editor = useEditor({
    immediatelyRender: false,
    extensions: [
      StarterKit,
      Link.configure({ openOnClick: false }),
      AssetAwareImage,
      Table.configure({ resizable: false }),
      TableRow,
      TableHeader,
      TableCell,
      Placeholder.configure({
        placeholder: "Write fact-grounded GFM content...",
      }),
    ],
    content: "",
    onUpdate: ({ editor: ed }) => {
      if (syncingFromCodeRef.current) return;
      const md = htmlToMarkdown(
        ed.getHTML(),
        reverseInlineAssetMapRef.current
      );
      setContentMarkdown(md);
    },
  });

  // Fetch article once per articleId, decoupled from TipTap editor initialization
  useEffect(() => {
    let cancelled = false;
    syncedArticleIdRef.current = null;
    setErrorMessage(null);

    const fetchArticle = async () => {
      try {
        const loaded = await ipc.getArticle(articleId);
        if (cancelled) return;
        setArticle(loaded);
        setTitle(loaded.title);
        setSlug(loaded.slug);
        setMetaDescription(loaded.meta_description);
        setImageAlt(loaded.image_alt);
        setContentMarkdown(loaded.content_markdown);
        setCoverStyle(
          inferCoverStyleFromArticle(loaded, product.featured_image_style)
        );
        setFactReport(parseFactAuditFailClosed(loaded.fact_audit_json));
      } catch (err) {
        if (!cancelled) {
          setErrorMessage(formatError(err));
        }
      }
    };

    void fetchArticle();
    return () => {
      cancelled = true;
    };
  }, [articleId, product.featured_image_style]);

  // Sync fetched article Markdown into TipTap once when both editor and article are ready
  useEffect(() => {
    if (!editor || !article || article.id !== articleId) return;
    if (syncedArticleIdRef.current === article.id) return;
    syncedArticleIdRef.current = article.id;
    syncingFromCodeRef.current = true;
    editor.commands.setContent(markdownToHtml(article.content_markdown));
    syncingFromCodeRef.current = false;
  }, [editor, article, articleId]);

  // Resolve local 2x WebP cover only when the article or cover path changes (never on keystrokes)
  useEffect(() => {
    if (!article) {
      setLocalCoverDataUrl(null);
      return;
    }
    let cancelled = false;
    const coverCandidate = article.image_local_path || article.image_url;

    const loadCoverPreview = async () => {
      if (isPreviewableCoverImageUrl(article.image_url)) {
        if (!cancelled) setLocalCoverDataUrl(article.image_url);
      } else if (coverCandidate) {
        try {
          const resolved = await ipc.readLocalAssetDataUrl(coverCandidate);
          if (!cancelled) setLocalCoverDataUrl(resolved);
        } catch {
          if (!cancelled) setLocalCoverDataUrl(null);
        }
      } else if (!cancelled) {
        setLocalCoverDataUrl(null);
      }
    };

    void loadCoverPreview();
    return () => {
      cancelled = true;
    };
  }, [article?.id, article?.image_url, article?.image_local_path]);

  // Resolve inline local diagrams only for unmapped refs in contentMarkdown
  useEffect(() => {
    if (!article) {
      setInlineDiagrams([]);
      return;
    }
    let cancelled = false;

    const loadInlineDiagrams = async () => {
      const matches = Array.from(
        contentMarkdown.matchAll(/!\[([^\]]*)\]\(([^)]+)\)/g)
      );
      const previews: { alt: string; ref: string; src: string }[] = [];
      const nextForward: Record<string, string> = {
        ...inlineAssetMapRef.current,
      };
      const nextReverse: Record<string, string> = {
        ...reverseInlineAssetMapRef.current,
      };
      let addedNewInlineMapping = false;

      for (const m of matches) {
        const alt = (m[1] ?? "").trim() || "Inline brand diagram";
        const ref = (m[2] ?? "").trim();
        if (!ref) continue;
        if (isPreviewableCoverImageUrl(ref)) {
          previews.push({ alt, ref, src: ref });
        } else if (nextForward[ref]) {
          previews.push({ alt, ref, src: nextForward[ref] });
        } else {
          try {
            const dataUrl = await ipc.readLocalAssetDataUrl(ref);
            if (dataUrl) {
              nextForward[ref] = dataUrl;
              nextReverse[dataUrl] = ref;
              addedNewInlineMapping = true;
              previews.push({ alt, ref, src: dataUrl });
            }
          } catch {
            // ignore unresolvable draft image path
          }
        }
      }
      if (!cancelled) {
        inlineAssetMapRef.current = nextForward;
        reverseInlineAssetMapRef.current = nextReverse;
        setInlineDiagrams(previews);
        if (addedNewInlineMapping && editor && editorMode === "tiptap") {
          syncingFromCodeRef.current = true;
          editor.commands.setContent(
            markdownToHtml(contentMarkdown, nextForward)
          );
          syncingFromCodeRef.current = false;
        }
      }
    };

    void loadInlineDiagrams();
    return () => {
      cancelled = true;
    };
  }, [article?.id, contentMarkdown, editor, editorMode]);

  // Live 14-check SEO scorer & deterministic slop linter (immediate on article load, 200ms debounced on edits)
  useEffect(() => {
    if (!article) return;
    let cancelled = false;
    const isInitialLoad = lastScoredArticleIdRef.current !== article.id;

    const runLiveChecks = async () => {
      try {
        const [score, slop] = await Promise.all([
          ipc.scoreArticleLive({
            article_id: article.id,
            product_id: product.id,
            keyword: article.keyword,
            title,
            slug,
            meta_description: metaDescription,
            content_markdown: contentMarkdown,
            image_alt: imageAlt,
            has_cover_image: Boolean(article.image_url || imageAlt),
          }),
          ipc.lintSlopLive(title, metaDescription, contentMarkdown),
        ]);
        if (!cancelled) {
          lastScoredArticleIdRef.current = article.id;
          setScoreReport(score);
          setSlopReport(slop);
        }
      } catch (err) {
        if (!cancelled) {
          setErrorMessage(formatError(err));
        }
      }
    };

    if (isInitialLoad) {
      void runLiveChecks();
      return () => {
        cancelled = true;
      };
    }

    const timer = window.setTimeout(() => {
      void runLiveChecks();
    }, 200);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, [
    article,
    product.id,
    title,
    slug,
    metaDescription,
    contentMarkdown,
    imageAlt,
  ]);

  const handleSwitchMode = (mode: "tiptap" | "markdown") => {
    if (mode === "tiptap" && editor) {
      syncingFromCodeRef.current = true;
      editor.commands.setContent(
        markdownToHtml(contentMarkdown, inlineAssetMapRef.current)
      );
      syncingFromCodeRef.current = false;
    }
    setEditorMode(mode);
  };

  const handleSaveEdits = async () => {
    if (!article) return;
    setErrorMessage(null);
    setSaving(true);
    try {
      const saved = await ipc.saveArticleEdits(article.id, {
        title,
        slug,
        meta_description: metaDescription,
        content_markdown: contentMarkdown,
        image_alt: imageAlt,
        reason: "desktop_editor_save",
      });
      setArticle(saved);
      setFactReport(parseFactAuditFailClosed(saved.fact_audit_json));
      setSlopReport(parseSlopLintFailClosed(saved.slop_lint_json));
      setToast("Saved article revision and recalculated 14-check SEO score.");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSaving(false);
    }
  };

  const handleRegenerateCover = async (styleId: string) => {
    if (!article) return;
    const normalizedStyle = normalizeCoverStyleId(styleId);
    setErrorMessage(null);
    setCoverStyle(normalizedStyle);
    try {
      const updated = await ipc.regenerateCover(article.id, normalizedStyle);
      setArticle(updated);
      setToast(
        `Regenerated 2x WebP cover using "${normalizedStyle}" SVG layout.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handlePublish = async () => {
    if (!article) return;
    setErrorMessage(null);
    setSaving(true);
    try {
      const targetStatus =
        article.status === "published" ? "published" : "ready";
      const saved = await ipc.saveArticleEdits(article.id, {
        title,
        slug,
        meta_description: metaDescription,
        content_markdown: contentMarkdown,
        image_alt: imageAlt,
        status: targetStatus,
        reason: "pre_publish_save",
      });
      setArticle(saved);
      const savedFact = parseFactAuditFailClosed(saved.fact_audit_json);
      const savedSlop = parseSlopLintFailClosed(saved.slop_lint_json);
      setFactReport(savedFact);
      setSlopReport(savedSlop);

      if (
        (saved.status !== "ready" && saved.status !== "published") ||
        !savedFact.passed ||
        !savedSlop.passed
      ) {
        if (!savedFact.passed) {
          setShowFactModal(true);
        }
        setErrorMessage(
          !savedFact.passed && savedSlop.passed
            ? "Business Knowledge fact-audit violations need review before publishing. Review them in the popup or Force Push."
            : "Cannot publish article: resolve all Business Knowledge fact-audit and no-ai-slop violations before publishing."
        );
        return;
      }

      const mode = article.status === "published" ? "update" : "create";
      const receipt = await ipc.publishArticle(saved.id, null, mode);
      const refreshed = await ipc.getArticle(saved.id);
      setArticle(refreshed);
      setToast(receipt.message);
    } catch (err) {
      const msg = formatError(err);
      setErrorMessage(msg);
      if (msg.toLowerCase().includes("fact")) {
        setShowFactModal(true);
      }
    } finally {
      setSaving(false);
    }
  };

  const handleReauditFacts = async () => {
    if (!article) return;
    setReauditing(true);
    setErrorMessage(null);
    try {
      const updated = await ipc.reauditArticleFacts(article.id);
      setArticle(updated);
      const parsed = parseFactAuditFailClosed(updated.fact_audit_json);
      setFactReport(parsed);
      setToast(
        parsed.passed
          ? "Fact audit passed. Article is ready to publish."
          : `Fact audit found ${parsed.violations.length} violation(s).`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setReauditing(false);
    }
  };

  if (!article) {
    return (
      <div className="mx-auto max-w-4xl space-y-4 p-8">
        {errorMessage ? (
          <>
            <button
              type="button"
              onClick={onBack}
              className="inline-flex items-center gap-1 rounded-lg border border-slate-200 bg-white px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
            >
              <ArrowLeft className="h-3.5 w-3.5" />
              Back to Content History
            </button>
            <div
              role="alert"
              className="rounded-lg border border-rose-200 bg-rose-50 px-4 py-2.5 text-xs font-medium text-rose-900"
            >
              {errorMessage}
            </div>
          </>
        ) : (
          <div className="text-sm text-slate-500">
            Loading article editor...
          </div>
        )}
      </div>
    );
  }

  return (
    <div className="mx-auto max-w-7xl space-y-4 p-6">
      {/* Top Action Bar */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white px-4 py-3 shadow-xs">
        <div className="flex items-center gap-3">
          <button
            type="button"
            onClick={onBack}
            className="inline-flex items-center gap-1 rounded-lg border border-slate-200 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
          >
            <ArrowLeft className="h-3.5 w-3.5" />
            History
          </button>
          <div>
            <div className="text-xs font-semibold text-slate-900">
              Primary Keyword:{" "}
              <span className="text-[#4a3fd6]">{article.keyword}</span>
            </div>
            <div className="text-[11px] text-slate-500">
              Status: <span className="font-mono">{article.status}</span>
              {article.force_published && (
                <span className="ml-1.5 rounded bg-amber-100 px-1.5 py-0.5 text-[10px] font-semibold text-amber-800">
                  Force Pushed
                </span>
              )}{" "}
              ·{" "}
              {(scoreReport?.word_count ?? article.word_count).toLocaleString()}{" "}
              words
            </div>
          </div>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-lg border border-slate-200 bg-slate-50 p-0.5">
            <button
              type="button"
              onClick={() => handleSwitchMode("tiptap")}
              className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-medium ${
                editorMode === "tiptap"
                  ? "bg-white text-slate-900 shadow-2xs"
                  : "text-slate-600"
              }`}
            >
              <Eye className="h-3.5 w-3.5" />
              TipTap WYSIWYG
            </button>
            <button
              type="button"
              onClick={() => handleSwitchMode("markdown")}
              className={`inline-flex items-center gap-1 rounded-md px-2.5 py-1 text-xs font-medium ${
                editorMode === "markdown"
                  ? "bg-white text-slate-900 shadow-2xs"
                  : "text-slate-600"
              }`}
            >
              <Code2 className="h-3.5 w-3.5" />
              Raw Markdown
            </button>
          </div>

          <button
            type="button"
            disabled={saving}
            onClick={() => void handleSaveEdits()}
            className="ow-btn-secondary"
          >
            <Save className="h-3.5 w-3.5" />
            Save Edits
          </button>

          <button
            type="button"
            disabled={saving}
            onClick={() => void handlePublish()}
            className="ow-btn-primary"
          >
            <Send className="h-3.5 w-3.5" />
            {article.status === "published"
              ? "Update Article"
              : "Publish Article"}
          </button>
        </div>
      </div>

      {errorMessage && (
        <div
          role="alert"
          className="flex items-center justify-between gap-2 rounded-lg border border-rose-200 bg-rose-50 px-4 py-2.5 text-xs font-medium text-rose-900"
        >
          <span>{errorMessage}</span>
          <button
            type="button"
            aria-label="Dismiss error"
            onClick={() => setErrorMessage(null)}
            className="text-rose-600 hover:text-rose-900"
          >
            ×
          </button>
        </div>
      )}

      {toast && (
        <div className="rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2 text-xs font-medium text-emerald-900">
          {toast}
        </div>
      )}

      {/* Split Editor + Live Diagnostics Pane */}
      <div className="grid grid-cols-1 gap-5 lg:grid-cols-12">
        {/* Left: Metadata, Cover Preview, and TipTap / Markdown Editor */}
        <div className="space-y-4 lg:col-span-8">
          {/* Metadata Inputs */}
          <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
            <div>
              <label
                htmlFor="article-title-input"
                className="block text-[11px] font-semibold uppercase tracking-wide text-slate-500"
              >
                Title ({title.length} / 30–65 chars)
              </label>
              <input
                id="article-title-input"
                type="text"
                value={title}
                onChange={(e) => setTitle(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-sm font-semibold text-slate-900 focus:border-[#4a3fd6] focus:outline-none"
              />
            </div>

            <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
              <div>
                <label
                  htmlFor="article-slug-input"
                  className="block text-[11px] font-semibold uppercase tracking-wide text-slate-500"
                >
                  URL Slug
                </label>
                <input
                  id="article-slug-input"
                  type="text"
                  value={slug}
                  onChange={(e) => setSlug(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 font-mono text-xs text-slate-800 focus:border-[#4a3fd6] focus:outline-none"
                />
              </div>
              <div>
                <label
                  htmlFor="article-alt-input"
                  className="block text-[11px] font-semibold uppercase tracking-wide text-slate-500"
                >
                  Cover Image Alt Text
                </label>
                <input
                  id="article-alt-input"
                  type="text"
                  value={imageAlt}
                  onChange={(e) => setImageAlt(e.target.value)}
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 text-xs text-slate-800 focus:border-[#4a3fd6] focus:outline-none"
                />
              </div>
            </div>

            <div>
              <label
                htmlFor="article-meta-input"
                className="block text-[11px] font-semibold uppercase tracking-wide text-slate-500"
              >
                Meta Description ({metaDescription.length} / 120–160 chars)
              </label>
              <textarea
                id="article-meta-input"
                rows={2}
                value={metaDescription}
                onChange={(e) => setMetaDescription(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 p-2.5 text-xs text-slate-800 focus:border-[#4a3fd6] focus:outline-none"
              />
            </div>
          </div>

          {/* Deterministic SVG Cover Style Switcher */}
          <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="flex items-center gap-2 text-xs font-semibold text-slate-800">
                <ImageIcon className="h-4 w-4 text-[#4a3fd6]" />
                Featured Title Cover (1200×630 @ 2x WebP via resvg)
              </div>
              <button
                type="button"
                onClick={() => void handleRegenerateCover(coverStyle)}
                className="inline-flex items-center gap-1 rounded-lg border border-slate-300 px-2.5 py-1 text-xs font-medium text-slate-700 hover:bg-slate-50"
              >
                <RefreshCw className="h-3 w-3" />
                Regenerate Cover
              </button>
            </div>

            <div className="mt-3 flex flex-wrap gap-1.5">
              {COVER_STYLES.map((st) => (
                <button
                  key={st.id}
                  type="button"
                  onClick={() => void handleRegenerateCover(st.id)}
                  className={`rounded-lg px-3 py-1 text-xs font-medium ${
                    coverStyle === st.id
                      ? "bg-[#4a3fd6] text-white"
                      : "bg-slate-100 text-slate-700 hover:bg-slate-200"
                  }`}
                >
                  {st.label}
                </button>
              ))}
            </div>

            {/*Deterministic Branded Preview Banner*/}
            {localCoverDataUrl ? (
              <div className="mt-3 space-y-2">
                <div className="overflow-hidden rounded-xl border border-slate-200 bg-slate-950/5 shadow-xs">
                  <img
                    src={localCoverDataUrl}
                    alt={imageAlt || title || article.title}
                    className="aspect-[1200/630] w-full object-cover"
                  />
                </div>
                <div className="flex items-center justify-between text-[11px] text-slate-500">
                  <span className="font-semibold uppercase tracking-wider text-slate-700">
                    {product.name} · {coverStyle.replace("_", " ")}
                  </span>
                  <span className="font-mono text-[10px]">
                    {article.image_url ?? article.image_local_path ?? "local-asset"}
                  </span>
                </div>
              </div>
            ) : (
              <div
                className="relative mt-3 flex h-36 flex-col justify-between overflow-hidden rounded-xl p-4 text-white shadow-inner"
                style={{
                  background: `linear-gradient(135deg, ${product.brand_color || "#4a3fd6"} 0%, #0f172a 100%)`,
                }}
              >
                <div className="relative z-10 flex items-center justify-between text-[11px] opacity-90">
                  <span className="font-semibold uppercase tracking-wider">
                    {product.name} · {coverStyle.replace("_", " ")}
                  </span>
                  <span className="font-mono text-[10px]">
                    {article.image_url ?? "local-asset"}
                  </span>
                </div>
                <div className="relative z-10 line-clamp-2 text-base font-bold tracking-tight">
                  {title}
                </div>
              </div>
            )}

            {inlineDiagrams.length > 0 && (
              <div className="mt-4 border-t border-slate-100 pt-3">
                <div className="mb-2 text-[11px] font-semibold uppercase tracking-wide text-slate-500">
                  Inline Brand Diagrams ({inlineDiagrams.length} × 1600×900 WebP)
                </div>
                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  {inlineDiagrams.map((diag, idx) => (
                    <div
                      key={`${diag.ref}-${idx}`}
                      className="overflow-hidden rounded-lg border border-slate-200 bg-slate-50"
                    >
                      <img
                        src={diag.src}
                        alt={diag.alt}
                        className="aspect-video w-full object-cover"
                      />
                      <div className="truncate px-2.5 py-1.5 text-[11px] text-slate-600">
                        {diag.alt}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>

          {/* TipTap WYSIWYG or Raw Markdown Editor */}
          <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            {editorMode === "tiptap" ? (
              <div>
                <div className="mb-3 flex flex-wrap gap-1.5 border-b border-slate-100 pb-2.5 text-xs">
                  <button
                    type="button"
                    onClick={() =>
                      editor?.chain().focus().toggleHeading({ level: 2 }).run()
                    }
                    className={`min-h-[30px] rounded border px-2.5 py-1 font-semibold transition-colors ${
                      editor?.isActive("heading", { level: 2 })
                        ? "border-[#4a3fd6] bg-[#4a3fd6]/10 text-[#4a3fd6]"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50"
                    }`}
                  >
                    H2
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      editor?.chain().focus().toggleHeading({ level: 3 }).run()
                    }
                    className={`min-h-[30px] rounded border px-2.5 py-1 font-semibold transition-colors ${
                      editor?.isActive("heading", { level: 3 })
                        ? "border-[#4a3fd6] bg-[#4a3fd6]/10 text-[#4a3fd6]"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50"
                    }`}
                  >
                    H3
                  </button>
                  <button
                    type="button"
                    onClick={() => editor?.chain().focus().toggleBold().run()}
                    className={`min-h-[30px] rounded border px-2.5 py-1 font-bold transition-colors ${
                      editor?.isActive("bold")
                        ? "border-[#4a3fd6] bg-[#4a3fd6]/10 text-[#4a3fd6]"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50"
                    }`}
                  >
                    B
                  </button>
                  <button
                    type="button"
                    onClick={() => editor?.chain().focus().toggleItalic().run()}
                    className={`min-h-[30px] rounded border px-2.5 py-1 italic transition-colors ${
                      editor?.isActive("italic")
                        ? "border-[#4a3fd6] bg-[#4a3fd6]/10 text-[#4a3fd6]"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50"
                    }`}
                  >
                    I
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      editor?.chain().focus().toggleBulletList().run()
                    }
                    className={`min-h-[30px] rounded border px-2.5 py-1 transition-colors ${
                      editor?.isActive("bulletList")
                        ? "border-[#4a3fd6] bg-[#4a3fd6]/10 text-[#4a3fd6]"
                        : "border-slate-200 text-slate-700 hover:bg-slate-50"
                    }`}
                  >
                    • List
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      editor
                        ?.chain()
                        .focus()
                        .insertTable({ rows: 3, cols: 3, withHeaderRow: true })
                        .run()
                    }
                    className="min-h-[30px] rounded border border-slate-200 px-2.5 py-1 text-slate-700 transition-colors hover:bg-slate-50"
                  >
                    + GFM Table
                  </button>
                </div>
                <div className="tiptap-editor">
                  <EditorContent editor={editor} />
                </div>
              </div>
            ) : (
              <div>
                <label
                  htmlFor="raw-markdown-textarea"
                  className="mb-1.5 block text-xs font-semibold text-slate-700"
                >
                  Raw Markdown Content
                </label>
                <textarea
                  id="raw-markdown-textarea"
                  aria-label="Raw Markdown Content"
                  rows={22}
                  value={contentMarkdown}
                  onChange={(e) => setContentMarkdown(e.target.value)}
                  className="w-full rounded-lg border border-slate-200 bg-slate-50 p-3.5 font-mono text-xs leading-relaxed text-slate-900 focus:border-[#4a3fd6] focus:bg-white focus:outline-none"
                />
              </div>
            )}
          </div>
        </div>

        {/* Right: 14-Check SEO Score, Fact Audit & Slop Linter */}
        <div className="space-y-4 lg:col-span-4">
          {/* 14-Check 100-Point SEO Score Panel */}
          <div
            data-testid="seo-score-panel"
            className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs"
          >
            <div className="flex items-center justify-between">
              <div>
                <h2 className="text-sm font-semibold text-slate-900">
                  14-Check SEO Score
                </h2>
                <p className="text-[11px] text-slate-500">
                  {scoreReport?.raw_points ?? 0} /{" "}
                  {scoreReport?.max_raw_points ?? 106} raw pts
                </p>
              </div>
              <div
                className={`rounded-xl px-3 py-1.5 font-mono text-lg font-bold ${
                  (scoreReport?.score ?? 0) >= 80
                    ? "bg-emerald-50 text-emerald-700"
                    : (scoreReport?.score ?? 0) >= 56
                      ? "bg-amber-50 text-amber-700"
                      : "bg-rose-50 text-rose-700"
                }`}
              >
                {scoreReport?.score ?? article.seo_score}/100
              </div>
            </div>

            <div className="mt-3 divide-y divide-slate-100">
              {(scoreReport?.checks ?? []).map((chk) => (
                <div
                  key={chk.key}
                  data-testid="seo-check-row"
                  className="flex items-center justify-between gap-2 py-2 text-xs"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 font-medium text-slate-800">
                      <span
                        className={`h-2 w-2 shrink-0 rounded-full ${
                          chk.passed
                            ? "bg-emerald-500"
                            : chk.earned_points > 0
                              ? "bg-amber-400"
                              : "bg-rose-400"
                        }`}
                      />
                      <span className="truncate">{chk.label}</span>
                    </div>
                    <div className="pl-3.5 text-[11px] text-slate-500">
                      {chk.detail}
                    </div>
                  </div>
                  <span className="shrink-0 font-mono text-[11px] font-semibold text-slate-700">
                    {chk.earned_points}/{chk.max_points}
                  </span>
                </div>
              ))}
            </div>
          </div>

          {/* Deterministic no-ai-slop Linter Panel */}
          <div
            data-testid="slop-lint-panel"
            className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs"
          >
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold text-slate-900">
                no-ai-slop Linter
              </h2>
              {slopReport?.passed ? (
                <span className="inline-flex items-center gap-1 rounded-full bg-emerald-50 px-2.5 py-0.5 text-[11px] font-semibold text-emerald-700">
                  <CheckCircle2 className="h-3 w-3" />
                  Clean
                </span>
              ) : (
                <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2.5 py-0.5 text-[11px] font-semibold text-rose-700">
                  <AlertTriangle className="h-3 w-3" />
                  {slopReport?.violations.length ?? 0} Violations
                </span>
              )}
            </div>

            {slopReport && slopReport.violations.length > 0 ? (
              <ul className="mt-2.5 space-y-1.5 text-xs">
                {slopReport.violations.map((v, idx) => (
                  <li
                    key={idx}
                    className="rounded-lg border border-rose-100 bg-rose-50/70 p-2 text-rose-900"
                  >
                    <span className="font-mono font-semibold">
                      &ldquo;{v.matched_text}&rdquo;
                    </span>{" "}
                    <span className="text-[11px] text-rose-700">
                      ({v.location}) — {v.message}
                    </span>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="mt-2 text-xs text-slate-500">
                Zero banned words, puffery phrases, heading emojis, or em-dash excesses detected.
              </p>
            )}
          </div>

          {/* Cross-Model Fact Audit Panel */}
          <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
            <div className="flex items-center justify-between gap-2">
              <h2 className="text-sm font-semibold text-slate-900">
                Business Knowledge Audit
              </h2>
              <div className="flex items-center gap-1.5">
                <span
                  className={`inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${
                    factReport.passed
                      ? "bg-emerald-50 text-emerald-700"
                      : "bg-amber-50 text-amber-800"
                  }`}
                >
                  <ShieldCheck className="h-3.5 w-3.5" />
                  {factReport.passed ? "Verified" : "Needs Fix"}
                </span>
              </div>
            </div>
            <div className="mt-2 flex flex-wrap items-center gap-2">
              <button
                type="button"
                disabled={reauditing}
                onClick={() => void handleReauditFacts()}
                className="ow-btn-secondary py-1 text-[11px]"
              >
                <RefreshCw
                  className={`h-3 w-3 ${reauditing ? "animate-spin" : ""}`}
                />
                {reauditing ? "Re-auditing..." : "Re-run Fact Audit"}
              </button>
              {!factReport.passed && (
                <button
                  type="button"
                  onClick={() => setShowFactModal(true)}
                  className="rounded-lg border border-amber-300 bg-amber-50 px-2.5 py-1 text-[11px] font-medium text-amber-900 hover:bg-amber-100"
                >
                  Review &amp; Force Push
                </button>
              )}
            </div>

            {factReport.violations.length === 0 ? (
              <p className="mt-2 text-xs text-slate-500">
                All factual claims align with enabled Business Knowledge for{" "}
                {product.name}.
              </p>
            ) : (
              <ul className="mt-2.5 space-y-2 text-xs">
                {factReport.violations.map((fv, idx) => (
                  <li
                    key={idx}
                    className="rounded-lg border border-amber-200 bg-amber-50 p-2.5 text-amber-950"
                  >
                    <div className="font-medium">&ldquo;{fv.quote}&rdquo;</div>
                    <div className="mt-1 text-[11px] text-amber-800">
                      {fv.explanation}
                    </div>
                    <div className="mt-1 text-[11px] font-semibold text-emerald-800">
                      Suggested fix: {fv.fix}
                    </div>
                  </li>
                ))}
              </ul>
            )}
          </div>
        </div>
      </div>

      <BusinessFactsReviewModal
        open={showFactModal}
        productName={product.name}
        articles={article && !factReport.passed ? [article] : []}
        onClose={() => setShowFactModal(false)}
        onOpenEditor={() => setShowFactModal(false)}
        onArticleUpdated={(updated) => {
          setArticle(updated);
          setFactReport(parseFactAuditFailClosed(updated.fact_audit_json));
        }}
        onPublished={(updated, message) => {
          setArticle(updated);
          setFactReport(parseFactAuditFailClosed(updated.fact_audit_json));
          setToast(message);
        }}
      />
    </div>
  );
}
