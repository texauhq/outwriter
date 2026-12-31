import React, { useCallback, useEffect, useState } from "react";
import { FileEdit, Image as ImageIcon, Search } from "lucide-react";
import { Article, ArticleStatus, Product, formatError, ipc } from "../lib/ipc";

interface ArticlesViewProps {
  product: Product;
  onOpenArticle: (article: Article) => void;
}

export default function ArticlesView({
  product,
  onOpenArticle,
}: ArticlesViewProps): React.ReactElement {
  const [articles, setArticles] = useState<Article[]>([]);
  const [search, setSearch] = useState<string>("");
  const [statusFilter, setStatusFilter] = useState<ArticleStatus | "all">(
    "all"
  );
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const loadArticles = useCallback(async () => {
    try {
      const list = await ipc.listArticles(product.id);
      setArticles(list);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    setErrorMessage(null);
    void loadArticles();
  }, [loadArticles]);

  const filtered = articles.filter((art) => {
    if (statusFilter !== "all" && art.status !== statusFilter) return false;
    const q = search.trim().toLowerCase();
    if (
      q &&
      !art.title.toLowerCase().includes(q) &&
      !art.keyword.toLowerCase().includes(q) &&
      !art.slug.toLowerCase().includes(q)
    ) {
      return false;
    }
    return true;
  });

  const detectCoverLabel = (imageUrl: string | null): string => {
    if (!imageUrl) return "Signature";
    if (imageUrl.includes("blueprint")) return "Blueprint";
    if (imageUrl.includes("editorial_collage")) return "Collage";
    if (imageUrl.includes("sketch")) return "Sketch";
    return "Signature";
  };

  return (
    <div className="mx-auto max-w-6xl space-y-5 p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Content History
          </h1>
          <p className="text-xs text-slate-500">
            Generated, fact-audited, and published articles for{" "}
            <span className="font-medium text-slate-700">{product.name}</span>.
          </p>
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

      {/* Search & Status Filter */}
      <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white p-3 shadow-xs">
        <div className="relative flex-1">
          <Search className="pointer-events-none absolute top-2.5 left-3 h-4 w-4 text-slate-400" />
          <input
            type="search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Search by title, keyword, or slug..."
            aria-label="Search articles"
            className="ow-input bg-slate-50 pl-9 text-xs focus:bg-white"
          />
        </div>

        <div className="flex flex-wrap gap-1.5">
          {(
            [
              ["all", "All"],
              ["published", "Published"],
              ["ready", "Ready"],
              ["human_review", "Human Review"],
              ["draft", "Draft"],
              ["publish_failed", "Failed"],
            ] as const
          ).map(([st, label]) => (
            <button
              key={st}
              type="button"
              onClick={() => setStatusFilter(st)}
              className={`rounded-full px-3 py-1 text-xs font-medium ${
                statusFilter === st
                  ? "bg-[#4a3fd6] text-white"
                  : "bg-slate-100 text-slate-600 hover:bg-slate-200"
              }`}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {/* Articles Table */}
      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xs">
        {filtered.length === 0 ? (
          <div className="p-10 text-center text-xs text-slate-500">
            No articles match your filter.
          </div>
        ) : (
          <table className="w-full text-left text-xs">
            <thead className="border-b border-slate-200 bg-slate-50 text-[11px] uppercase text-slate-500">
              <tr>
                <th className="px-4 py-3">Cover</th>
                <th className="px-4 py-3">Article &amp; Keyword</th>
                <th className="px-4 py-3">Status</th>
                <th className="px-4 py-3">Words</th>
                <th className="px-4 py-3">14-Check SEO Score</th>
                <th className="px-4 py-3 text-right">Editor</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100">
              {filtered.map((art) => {
                const scoreClass =
                  art.seo_score >= 80
                    ? "bg-emerald-50 text-emerald-700 ring-emerald-200"
                    : art.seo_score >= 56
                      ? "bg-amber-50 text-amber-700 ring-amber-200"
                      : "bg-rose-50 text-rose-700 ring-rose-200";
                const statusClass =
                  art.status === "published"
                    ? "bg-emerald-100 text-emerald-800"
                    : art.status === "ready"
                      ? "bg-indigo-100 text-[#4a3fd6]"
                      : art.status === "human_review"
                        ? "bg-amber-100 text-amber-800"
                        : art.status === "publish_failed"
                          ? "bg-rose-100 text-rose-800"
                          : "bg-slate-100 text-slate-700";

                return (
                  <tr key={art.id} className="hover:bg-slate-50/70">
                    <td className="px-4 py-3">
                      <div
                        className="flex h-11 w-20 flex-col items-center justify-center rounded-lg text-[10px] font-semibold text-white shadow-2xs"
                        style={{
                          backgroundColor: product.brand_color || "#4a3fd6",
                        }}
                      >
                        <ImageIcon className="mb-0.5 h-3 w-3 opacity-80" />
                        {detectCoverLabel(art.image_url)}
                      </div>
                    </td>
                    <td className="px-4 py-3">
                      <div className="text-sm font-semibold text-slate-900">
                        {art.title}
                      </div>
                      <div className="mt-0.5 text-[11px] text-slate-500">
                        Keyword:{" "}
                        <span className="font-medium text-slate-700">
                          {art.keyword}
                        </span>{" "}
                        · /{art.slug}
                      </div>
                    </td>
                    <td className="px-4 py-3">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span
                          className={`rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${statusClass}`}
                        >
                          {art.status === "human_review"
                            ? "Human Review"
                            : art.status}
                        </span>
                        {art.force_published && (
                          <span className="rounded-full bg-amber-100 px-2 py-0.5 text-[10px] font-semibold text-amber-800">
                            Force Pushed
                          </span>
                        )}
                        {art.content_collection &&
                          art.content_collection !== "blog" && (
                            <span className="rounded-full bg-slate-100 px-2 py-0.5 text-[10px] font-medium text-slate-600">
                              {art.content_collection}
                            </span>
                          )}
                      </div>
                    </td>
                    <td className="px-4 py-3 font-mono text-slate-700">
                      {art.word_count.toLocaleString()}
                    </td>
                    <td className="px-4 py-3">
                      <span
                        className={`inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 font-mono text-xs font-semibold ring-1 ${scoreClass}`}
                      >
                        {art.seo_score}/100
                      </span>
                    </td>
                    <td className="px-4 py-3 text-right">
                      <button
                        type="button"
                        aria-label={`Open ${art.title}`}
                        onClick={() => onOpenArticle(art)}
                        className="ow-btn-primary"
                      >
                        <FileEdit className="h-3.5 w-3.5" />
                        Edit
                      </button>
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </div>
    </div>
  );
}
