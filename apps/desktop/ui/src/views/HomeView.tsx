import React, { useCallback, useEffect, useState } from "react";
import {
  ArrowUpRight,
  BarChart3,
  Calendar,
  CheckCircle2,
  ExternalLink,
  RefreshCw,
  Sparkles,
  TrendingUp,
} from "lucide-react";
import { NavView } from "../App";
import {
  Article,
  CitationSummaryMatrix,
  GscPageMetric,
  ImprovementTask,
  KeywordRecord,
  Product,
  ScheduledKeyword,
  formatError,
  ipc,
} from "../lib/ipc";

interface HomeViewProps {
  product: Product;
  onNavigate: (view: NavView) => void;
  onOpenArticle: (article: Article) => void;
}

export default function HomeView({
  product,
  onNavigate,
  onOpenArticle,
}: HomeViewProps): React.ReactElement {
  const [metrics, setMetrics] = useState<GscPageMetric[]>([]);
  const [articles, setArticles] = useState<Article[]>([]);
  const [scheduled, setScheduled] = useState<ScheduledKeyword[]>([]);
  const [stored, setStored] = useState<KeywordRecord[]>([]);
  const [improvements, setImprovements] = useState<ImprovementTask[]>([]);
  const [citations, setCitations] = useState<CitationSummaryMatrix | null>(null);
  const [syncing, setSyncing] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const loadDashboard = useCallback(async () => {
    try {
      const [m, arts, cal, backlog, imps, cits] = await Promise.all([
        ipc.listGscMetrics(product.id),
        ipc.listArticles(product.id),
        ipc.listCalendar(product.id),
        ipc.listStoredKeywords(product.id),
        ipc.listImprovements(product.id),
        ipc.listCitations(product.id),
      ]);
      setMetrics(m);
      setArticles(arts);
      setScheduled(cal);
      setStored(backlog);
      setImprovements(imps);
      setCitations(cits);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    setErrorMessage(null);
    void loadDashboard();
  }, [loadDashboard]);

  const handleSyncGsc = async () => {
    setErrorMessage(null);
    setSyncing(true);
    try {
      const updated = await ipc.syncGsc(product.id);
      setMetrics(updated);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSyncing(false);
    }
  };

  const totalClicks = metrics.reduce((acc, m) => acc + m.clicks, 0);
  const totalImpressions = metrics.reduce((acc, m) => acc + m.impressions, 0);
  const avgCtr =
    totalImpressions > 0 ? ((totalClicks / totalImpressions) * 100).toFixed(2) : "0.00";
  const avgPos =
    metrics.length > 0
      ? (
          metrics.reduce((acc, m) => acc + m.avg_position, 0) / metrics.length
        ).toFixed(1)
      : "—";

  const publishedCount = articles.filter((a) => a.status === "published").length;
  const plannedCount = scheduled.filter((s) => s.status === "scheduled").length;

  const sourceCounts = [...scheduled, ...stored].reduce<Record<string, number>>(
    (acc, item) => {
      acc[item.generation_source] = (acc[item.generation_source] ?? 0) + 1;
      return acc;
    },
    {}
  );

  return (
    <div className="mx-auto max-w-6xl space-y-6 p-6">
      {/* Workspace Header */}
      <div className="flex flex-wrap items-center justify-between gap-4 rounded-2xl border border-slate-200 bg-white p-5 shadow-xs">
        <div className="flex items-center gap-3.5">
          <div
            className="flex h-11 w-11 items-center justify-center rounded-xl text-base font-bold text-white shadow-xs"
            style={{ backgroundColor: product.brand_color || "#4a3fd6" }}
          >
            {product.name.slice(0, 2).toUpperCase()}
          </div>
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <h1 className="text-xl font-bold tracking-tight text-slate-900">
                {product.name}
              </h1>
              <a
                href={product.website_url}
                target="_blank"
                rel="noreferrer"
                className="inline-flex items-center gap-1 rounded-full bg-slate-100 px-2.5 py-0.5 text-xs font-medium text-slate-600 transition-colors hover:bg-slate-200 hover:text-slate-900"
              >
                {product.website_url}
                <ExternalLink className="h-3 w-3" />
              </a>
            </div>
            <p className="mt-1 line-clamp-2 max-w-2xl text-xs text-slate-500">
              {product.description_md || "Local SEO & content automation workspace"}
            </p>
          </div>
        </div>

        <div className="flex items-center gap-2.5">
          <button
            type="button"
            onClick={handleSyncGsc}
            disabled={syncing}
            className="ow-btn-secondary"
          >
            <RefreshCw className={`h-3.5 w-3.5 ${syncing ? "animate-spin" : ""}`} />
            {syncing ? "Syncing GSC..." : "Sync GSC 28d"}
          </button>
          <button
            type="button"
            onClick={() => onNavigate("planner")}
            className="ow-btn-primary"
          >
            <Calendar className="h-3.5 w-3.5" />
            Plan Keywords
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

      {/* 28-Day GSC Metrics Grid */}
      <div className="grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="flex items-center justify-between text-xs font-medium text-slate-500">
            <span>28d Organic Clicks</span>
            <TrendingUp className="h-4 w-4 text-emerald-600" />
          </div>
          <div className="mt-2 text-2xl font-bold text-slate-900">
            {totalClicks.toLocaleString()}
          </div>
          <div className="mt-1 text-[11px] text-slate-500">
            Across {metrics.length} tracked blog URLs
          </div>
        </div>

        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="flex items-center justify-between text-xs font-medium text-slate-500">
            <span>28d Impressions</span>
            <BarChart3 className="h-4 w-4 text-[#4a3fd6]" />
          </div>
          <div className="mt-2 text-2xl font-bold text-slate-900">
            {totalImpressions.toLocaleString()}
          </div>
          <div className="mt-1 text-[11px] text-slate-500">
            CTR {avgCtr}% · Avg Position {avgPos}
          </div>
        </div>

        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="flex items-center justify-between text-xs font-medium text-slate-500">
            <span>Published / Planned</span>
            <CheckCircle2 className="h-4 w-4 text-[#4a3fd6]" />
          </div>
          <div className="mt-2 text-2xl font-bold text-slate-900">
            {publishedCount}{" "}
            <span className="text-base font-normal text-slate-400">
              / {plannedCount} scheduled
            </span>
          </div>
          <div className="mt-1 text-[11px] text-slate-500">
            {stored.length} keywords in backlog
          </div>
        </div>

        <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
          <div className="flex items-center justify-between text-xs font-medium text-slate-500">
            <span>GSC Refresh Queue</span>
            <Sparkles className="h-4 w-4 text-amber-500" />
          </div>
          <div className="mt-2 text-2xl font-bold text-slate-900">
            {improvements.length}
          </div>
          <button
            type="button"
            onClick={() => onNavigate("improvements")}
            className="mt-1 inline-flex items-center gap-1 text-[11px] font-medium text-[#4a3fd6] hover:underline"
          >
            Review striking-distance posts
            <ArrowUpRight className="h-3 w-3" />
          </button>
        </div>
      </div>

      {/* 3-Engine AI Citations Scoreboard */}
      <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
        <div className="flex items-center justify-between">
          <div>
            <h2 className="text-sm font-semibold text-slate-900">
              3-Engine AI Citation Share of Voice
            </h2>
            <p className="text-xs text-slate-500">
              Live grounded buyer-question visibility across Claude, Codex (--search), and Gemini
            </p>
          </div>
          <button
            type="button"
            onClick={() => onNavigate("citations")}
            className="text-xs font-medium text-[#4a3fd6] hover:underline"
          >
            Open Citation Matrix →
          </button>
        </div>

        <div className="mt-4 grid grid-cols-1 gap-3 sm:grid-cols-3">
          {(["claude", "codex", "gemini"] as const).map((engine) => {
            const stat = citations?.per_engine.find((e) => e.engine === engine);
            const pct = stat ? Math.round(stat.mention_rate * 100) : 0;
            const label =
              engine === "claude"
                ? "Claude WebSearch"
                : engine === "codex"
                  ? "Codex --search"
                  : "Gemini Grounding";
            return (
              <div
                key={engine}
                className="rounded-lg border border-slate-100 bg-slate-50/70 p-3.5"
              >
                <div className="flex items-center justify-between text-xs">
                  <span className="font-semibold text-slate-800">{label}</span>
                  <span className="font-mono font-semibold text-[#4a3fd6]">
                    {pct}%
                  </span>
                </div>
                <div className="mt-2 h-2 w-full overflow-hidden rounded-full bg-slate-200">
                  <div
                    className="h-full rounded-full bg-[#4a3fd6] transition-all"
                    style={{ width: `${pct}%` }}
                  />
                </div>
                <div className="mt-1.5 text-[11px] text-slate-500">
                  {stat?.mentions_count ?? 0} / {stat?.total_runs ?? 0} buyer runs named{" "}
                  {product.name}
                </div>
              </div>
            );
          })}
        </div>
      </div>

      {/* Bottom Split: Top Articles & Keyword Generation Sources */}
      <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
        <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-2">
          <div className="flex items-center justify-between">
            <h2 className="text-sm font-semibold text-slate-900">
              Recent &amp; Top Scored Articles
            </h2>
            <button
              type="button"
              onClick={() => onNavigate("articles")}
              className="text-xs font-medium text-[#4a3fd6] hover:underline"
            >
              View All ({articles.length})
            </button>
          </div>
          {articles.length === 0 ? (
            <p className="mt-4 text-xs text-slate-500">
              No articles generated yet. Schedule a keyword in Content Planner to generate your first fact-grounded post.
            </p>
          ) : (
            <div className="mt-3 divide-y divide-slate-100">
              {articles.slice(0, 5).map((art) => (
                <div
                  key={art.id}
                  className="flex items-center justify-between gap-3 py-3"
                >
                  <div className="min-w-0">
                    <button
                      type="button"
                      onClick={() => onOpenArticle(art)}
                      className="truncate text-left text-sm font-medium text-slate-900 hover:text-[#4a3fd6]"
                    >
                      {art.title}
                    </button>
                    <div className="mt-0.5 text-xs text-slate-500">
                      /{art.slug} · {art.word_count.toLocaleString()} words ·{" "}
                      <span className="capitalize">{art.status.replace("_", " ")}</span>
                    </div>
                  </div>
                  <span
                    className={`shrink-0 rounded-full px-2.5 py-0.5 text-xs font-semibold ${
                      art.seo_score >= 80
                        ? "bg-emerald-50 text-emerald-700"
                        : art.seo_score >= 56
                          ? "bg-amber-50 text-amber-700"
                          : "bg-rose-50 text-rose-700"
                    }`}
                  >
                    SEO {art.seo_score}/100
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>

        <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
          <h2 className="text-sm font-semibold text-slate-900">
            Keyword Discovery Sources
          </h2>
          <p className="mt-0.5 text-xs text-slate-500">
            Origin breakdown across calendar &amp; stored backlog
          </p>
          <div className="mt-4 space-y-2.5">
            {(["playbook", "chat", "gsc", "competitor", "audience"] as const).map(
              (src) => (
                <div
                  key={src}
                  className="flex items-center justify-between rounded-lg bg-slate-50 px-3 py-2 text-xs"
                >
                  <span className="font-medium uppercase tracking-wide text-slate-600">
                    {src}
                  </span>
                  <span className="font-mono font-semibold text-slate-900">
                    {sourceCounts[src] ?? 0}
                  </span>
                </div>
              )
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
