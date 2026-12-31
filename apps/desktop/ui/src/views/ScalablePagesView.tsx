import React, { useCallback, useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  BookMarked,
  CheckCircle2,
  Clipboard,
  Database,
  ExternalLink,
  LayoutGrid,
  List,
  Plus,
  RefreshCw,
  Search,
  ShieldCheck,
  Sparkles,
  X,
} from "lucide-react";
import { NavView } from "../App";
import { SettingsTab } from "./SettingsView";
import {
  Article,
  CmsSchemaCheckReport,
  ContentCollection,
  Integration,
  Product,
  ScalableHubSummary,
  ScalablePageItem,
  ScalablePageStage,
  ScalablePagesOverview,
  formatError,
  ipc,
} from "../lib/ipc";

interface ScalablePagesViewProps {
  product: Product;
  onOpenArticle: (article: Article | string) => void;
  onProductUpdated: (product: Product) => void;
  onNavigate?: (view: NavView, settingsTab?: SettingsTab) => void;
}

const STAGES: {
  id: ScalablePageStage;
  label: string;
  subtitle: string;
  accentClass: string;
}[] = [
  {
    id: "backlog",
    label: "Backlog",
    subtitle: "Stored terms & ideas",
    accentClass: "border-t-slate-400",
  },
  {
    id: "planned",
    label: "Planned",
    subtitle: "Scheduled on calendar",
    accentClass: "border-t-indigo-400",
  },
  {
    id: "in_review",
    label: "In Review",
    subtitle: "Draft & QA checks",
    accentClass: "border-t-violet-500",
  },
  {
    id: "human_review",
    label: "Human Review",
    subtitle: "Paused for sign-off",
    accentClass: "border-t-amber-500",
  },
  {
    id: "live",
    label: "Live",
    subtitle: "Published or crawled",
    accentClass: "border-t-emerald-500",
  },
  {
    id: "needs_update",
    label: "Needs Update",
    subtitle: "Refresh or GSC decay",
    accentClass: "border-t-rose-500",
  },
];

function getTodayIsoUtc(): string {
  return new Date().toISOString().slice(0, 10);
}

export default function ScalablePagesView({
  product,
  onOpenArticle,
  onProductUpdated,
  onNavigate,
}: ScalablePagesViewProps): React.ReactElement {
  const [overview, setOverview] = useState<ScalablePagesOverview | null>(null);
  const [integrations, setIntegrations] = useState<Integration[]>([]);
  const [selectedHub, setSelectedHub] = useState<"all" | ContentCollection>(
    "all"
  );
  const [viewMode, setViewMode] = useState<"kanban" | "table">("kanban");
  const [search, setSearch] = useState<string>("");
  const [stageFilter, setStageFilter] = useState<"all" | ScalablePageStage>(
    "all"
  );
  const [loading, setLoading] = useState<boolean>(true);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [toast, setToast] = useState<string | null>(null);

  // Quick-Add modal
  const [showQuickAdd, setShowQuickAdd] = useState<boolean>(false);
  const [quickHub, setQuickHub] = useState<ContentCollection>("glossary");
  const [quickTerms, setQuickTerms] = useState<string>("");
  const [quickPrefix, setQuickPrefix] = useState<string>("");
  const [quickSchedule, setQuickSchedule] = useState<boolean>(true);
  const [quickStartDate, setQuickStartDate] = useState<string>(getTodayIsoUtc);
  const [addingTerms, setAddingTerms] = useState<boolean>(false);

  // CMS Schema & Routing drawer
  const [schemaHub, setSchemaHub] = useState<ContentCollection | null>(null);
  const [routingPrefix, setRoutingPrefix] = useState<string>("");
  const [routingIntegrationId, setRoutingIntegrationId] = useState<string>("");
  const [routingCollection, setRoutingCollection] = useState<string>("");
  const [savingRouting, setSavingRouting] = useState<boolean>(false);
  const [verifyingSchema, setVerifyingSchema] = useState<boolean>(false);
  const [schemaReport, setSchemaReport] =
    useState<CmsSchemaCheckReport | null>(null);
  const [copiedSnippet, setCopiedSnippet] = useState<boolean>(false);

  const loadData = useCallback(async () => {
    setLoading(true);
    setErrorMessage(null);
    try {
      const [ov, ints] = await Promise.all([
        ipc.getScalablePagesOverview(product.id),
        ipc.listIntegrations(product.id),
      ]);
      setOverview(ov);
      setIntegrations(ints);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setLoading(false);
    }
  }, [product.id]);

  useEffect(() => {
    void loadData();
  }, [loadData]);

  const hubs = overview?.hubs ?? [];
  const recommendedHubs = hubs.filter((h) => h.status === "recommended");
  const activeHubSummary: ScalableHubSummary | null =
    selectedHub === "all"
      ? null
      : (hubs.find((h) => h.hub_id === selectedHub) ?? null);

  const filteredItems = useMemo(() => {
    const items = overview?.items ?? [];
    const q = search.trim().toLowerCase();
    return items.filter((item) => {
      if (selectedHub !== "all" && item.hub_id !== selectedHub) return false;
      if (stageFilter !== "all" && item.stage !== stageFilter) return false;
      if (!q) return true;
      return (
        item.title.toLowerCase().includes(q) ||
        (item.keyword ?? "").toLowerCase().includes(q) ||
        item.url_or_path.toLowerCase().includes(q)
      );
    });
  }, [overview?.items, selectedHub, stageFilter, search]);

  const openSchemaDrawer = (hub: ScalableHubSummary) => {
    setSchemaHub(hub.hub_id);
    setRoutingPrefix(hub.config.target_path_prefix ?? hub.default_path_prefix);
    setRoutingIntegrationId(hub.config.integration_id ?? "");
    setRoutingCollection(hub.config.cms_collection_override ?? "");
    setSchemaReport(null);
    setCopiedSnippet(false);
  };

  const handleSaveRouting = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!schemaHub) return;
    const existing = hubs.find((h) => h.hub_id === schemaHub);
    setSavingRouting(true);
    setErrorMessage(null);
    try {
      const updatedProd = await ipc.updateScalableHubConfig(
        product.id,
        schemaHub,
        {
          enabled: true,
          dismissed: false,
          target_path_prefix: routingPrefix.trim() || null,
          integration_id: routingIntegrationId || null,
          cms_collection_override: routingCollection.trim() || null,
          schema_status: existing?.config.schema_status ?? null,
          schema_verified_at: existing?.config.schema_verified_at ?? null,
        }
      );
      onProductUpdated(updatedProd);
      setToast(`Saved CMS routing for ${existing?.label ?? schemaHub}.`);
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSavingRouting(false);
    }
  };

  const handleVerifySchema = async () => {
    if (!schemaHub) return;
    setVerifyingSchema(true);
    setErrorMessage(null);
    try {
      const report = await ipc.verifyCmsSchema(
        product.id,
        schemaHub,
        routingIntegrationId || null,
        routingCollection.trim() || null
      );
      setSchemaReport(report);
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setVerifyingSchema(false);
    }
  };

  const handleLaunchHub = async (hub: ScalableHubSummary) => {
    setErrorMessage(null);
    try {
      const updatedProd = await ipc.updateScalableHubConfig(
        product.id,
        hub.hub_id,
        {
          ...hub.config,
          enabled: true,
          dismissed: false,
        }
      );
      onProductUpdated(updatedProd);
      setSelectedHub(hub.hub_id);
      setQuickHub(hub.hub_id);
      setQuickPrefix(hub.effective_path_prefix);
      setToast(`${hub.label} hub enabled.`);
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleDismissHub = async (hub: ScalableHubSummary) => {
    setErrorMessage(null);
    try {
      const updatedProd = await ipc.updateScalableHubConfig(
        product.id,
        hub.hub_id,
        {
          ...hub.config,
          dismissed: true,
        }
      );
      onProductUpdated(updatedProd);
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleLaunchPlaybook = async (hub: ScalableHubSummary) => {
    if (!hub.playbook_id) return;
    setErrorMessage(null);
    try {
      const turn = await ipc.sendKeywordChat({
        product_id: product.id,
        conversation_id: null,
        playbook_id: hub.playbook_id,
        user_message: hub.research_prompt,
      });
      setToast(
        `Launched ${hub.label} AI Playbook (${turn.scheduled_keywords.length} keywords scheduled, ${turn.discovered_keywords.length} added to backlog).`
      );
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleQuickAddSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    const terms = quickTerms
      .split(/\r?\n/)
      .map((t) => t.trim())
      .filter(Boolean);
    if (terms.length === 0) {
      setErrorMessage("Enter at least one page topic or glossary term.");
      return;
    }
    setAddingTerms(true);
    setErrorMessage(null);
    try {
      const res = await ipc.quickAddScalablePages({
        product_id: product.id,
        hub_id: quickHub,
        terms,
        target_path_prefix: quickPrefix.trim() || null,
        schedule_on_calendar: quickSchedule,
        start_date_utc: quickSchedule ? quickStartDate : null,
      });
      setShowQuickAdd(false);
      setQuickTerms("");
      setToast(
        `Added ${res.added_to_backlog} term(s) and scheduled ${res.scheduled.length} slot(s).`
      );
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setAddingTerms(false);
    }
  };

  const handleCreateRefreshTask = async (item: ScalablePageItem) => {
    setErrorMessage(null);
    try {
      await ipc.createManualImprovementTask(product.id, item.url_or_path);
      setToast(`Created refresh task for ${item.title}.`);
      await loadData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const renderSchemaBadge = (status?: string | null) => {
    if (status === "verified") {
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-emerald-50 px-2 py-0.5 text-[10px] font-semibold text-emerald-700">
          <ShieldCheck className="h-3 w-3" />
          Schema Verified
        </span>
      );
    }
    if (status === "missing_schema" || status === "auth_error") {
      return (
        <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-semibold text-rose-700">
          <AlertTriangle className="h-3 w-3" />
          Schema Needs Setup
        </span>
      );
    }
    return (
      <span className="inline-flex items-center gap-1 rounded-full bg-amber-50 px-2 py-0.5 text-[10px] font-semibold text-amber-800">
        Schema Unverified
      </span>
    );
  };

  const renderItemActions = (item: ScalablePageItem) => (
    <div className="mt-2 flex flex-wrap items-center gap-1">
      {item.article_id && (
        <button
          type="button"
          onClick={() => onOpenArticle(item.article_id!)}
          className="rounded border border-slate-200 bg-slate-50 px-2 py-0.5 text-[10px] font-medium text-slate-700 hover:bg-slate-100"
        >
          Open
        </button>
      )}
      {item.source_kind === "crawled_url" && !item.improvement_task_id && (
        <button
          type="button"
          onClick={() => void handleCreateRefreshTask(item)}
          className="rounded border border-indigo-200 bg-indigo-50 px-2 py-0.5 text-[10px] font-medium text-[#4a3fd6] hover:bg-indigo-100"
        >
          Create Refresh Task
        </button>
      )}
      {item.improvement_task_id && onNavigate && (
        <button
          type="button"
          onClick={() => onNavigate("improvements")}
          className="rounded border border-rose-200 bg-rose-50 px-2 py-0.5 text-[10px] font-medium text-rose-800 hover:bg-rose-100"
        >
          View Refresh Task
        </button>
      )}
    </div>
  );

  return (
    <div className="mx-auto max-w-7xl space-y-5 p-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Scalable Landing Pages
          </h1>
          <p className="text-xs text-slate-500">
            Unified inventory for glossaries, SEO playbooks, templates,
            comparisons, and alternatives &mdash; plus CMS schema verification.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-lg border border-slate-200 bg-white p-0.5">
            <button
              type="button"
              onClick={() => setViewMode("kanban")}
              className={`inline-flex items-center gap-1 rounded-md px-3 py-1.5 text-xs font-medium ${
                viewMode === "kanban"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              <LayoutGrid className="h-3.5 w-3.5" />
              Kanban
            </button>
            <button
              type="button"
              onClick={() => setViewMode("table")}
              className={`inline-flex items-center gap-1 rounded-md px-3 py-1.5 text-xs font-medium ${
                viewMode === "table"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              <List className="h-3.5 w-3.5" />
              Table
            </button>
          </div>

          <button
            type="button"
            onClick={() => {
              const target = activeHubSummary ?? hubs[0];
              if (target) openSchemaDrawer(target);
            }}
            className="ow-btn-secondary"
          >
            <Database className="h-3.5 w-3.5" />
            CMS Schema &amp; Routing
          </button>

          <button
            type="button"
            onClick={() => {
              if (selectedHub !== "all") {
                setQuickHub(selectedHub);
                setQuickPrefix(activeHubSummary?.effective_path_prefix ?? "");
              }
              setShowQuickAdd(true);
            }}
            className="ow-btn-primary"
          >
            <Plus className="h-3.5 w-3.5" />
            Quick Add Terms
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

      {/* Recommended Hubs Strip */}
      {recommendedHubs.length > 0 && (
        <div className="rounded-xl border border-indigo-200 bg-indigo-50/60 p-4">
          <div className="mb-2.5 flex items-center gap-2 text-xs font-semibold text-indigo-950">
            <Sparkles className="h-4 w-4 text-[#4a3fd6]" />
            Recommended Scalable Hubs for {product.name}
          </div>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
            {recommendedHubs.map((hub) => (
              <div
                key={hub.hub_id}
                className="flex flex-col justify-between rounded-lg border border-indigo-200/80 bg-white p-3 shadow-2xs"
              >
                <div>
                  <div className="flex items-center justify-between gap-2">
                    <span className="text-xs font-bold text-slate-900">
                      {hub.label}
                    </span>
                    <span className="font-mono text-[10px] text-slate-500">
                      {hub.default_path_prefix}
                    </span>
                  </div>
                  <p className="mt-1 text-[11px] text-slate-600">
                    {hub.recommended_reason || hub.description}
                  </p>
                </div>
                <div className="mt-3 flex flex-wrap items-center gap-1.5">
                  <button
                    type="button"
                    onClick={() => void handleLaunchHub(hub)}
                    className="ow-btn-primary py-1 text-[11px]"
                  >
                    Launch Hub
                  </button>
                  {hub.playbook_id && (
                    <button
                      type="button"
                      onClick={() => void handleLaunchPlaybook(hub)}
                      className="ow-btn-secondary py-1 text-[11px]"
                    >
                      <BookMarked className="h-3 w-3" />
                      AI Playbook
                    </button>
                  )}
                  <button
                    type="button"
                    onClick={() => void handleDismissHub(hub)}
                    className="ml-auto text-[11px] text-slate-400 hover:text-slate-600"
                  >
                    Dismiss
                  </button>
                </div>
              </div>
            ))}
          </div>
        </div>
      )}

      {/* 8 Hub Filter Tabs */}
      <div className="flex flex-wrap items-center gap-1.5">
        <button
          type="button"
          onClick={() => setSelectedHub("all")}
          className={`rounded-full px-3 py-1.5 text-xs font-medium ${
            selectedHub === "all"
              ? "bg-[#4a3fd6] text-white"
              : "bg-white text-slate-700 ring-1 ring-slate-200 hover:bg-slate-50"
          }`}
        >
          All Hubs ({overview?.items.length ?? 0})
        </button>
        {hubs.map((hub) => {
          const total =
            hub.live_count +
            hub.planned_count +
            hub.in_review_count +
            hub.human_review_count +
            hub.backlog_count +
            hub.needs_update_count;
          return (
            <button
              key={hub.hub_id}
              type="button"
              onClick={() => setSelectedHub(hub.hub_id)}
              className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 text-xs font-medium ${
                selectedHub === hub.hub_id
                  ? "bg-[#4a3fd6] text-white"
                  : "bg-white text-slate-700 ring-1 ring-slate-200 hover:bg-slate-50"
              }`}
            >
              <span>{hub.label}</span>
              <span
                className={`rounded-full px-1.5 py-0.5 text-[10px] ${
                  selectedHub === hub.hub_id
                    ? "bg-white/20 text-white"
                    : "bg-slate-100 text-slate-600"
                }`}
              >
                {total}
              </span>
            </button>
          );
        })}
      </div>

      {/* Selected Hub Summary Strip */}
      {activeHubSummary && (
        <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white px-4 py-3 shadow-2xs">
          <div>
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-sm font-semibold text-slate-900">
                {activeHubSummary.label}
              </span>
              <span className="rounded bg-slate-100 px-2 py-0.5 font-mono text-[11px] text-slate-600">
                {activeHubSummary.effective_path_prefix}
              </span>
              {renderSchemaBadge(activeHubSummary.config.schema_status)}
            </div>
            <p className="mt-0.5 text-xs text-slate-500">
              {activeHubSummary.description}
            </p>
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              onClick={() => openSchemaDrawer(activeHubSummary)}
              className="ow-btn-secondary py-1 text-xs"
            >
              <Database className="h-3.5 w-3.5" />
              Verify CMS Schema
            </button>
            {activeHubSummary.playbook_id && (
              <button
                type="button"
                onClick={() => void handleLaunchPlaybook(activeHubSummary)}
                className="ow-btn-subtle py-1 text-xs"
              >
                <Sparkles className="h-3.5 w-3.5" />
                Launch AI Playbook
              </button>
            )}
          </div>
        </div>
      )}

      {/* Search & Stage Filter */}
      <div className="flex flex-wrap items-center gap-3">
        <div className="relative flex-1 min-w-[220px]">
          <Search className="pointer-events-none absolute top-2.5 left-3 h-4 w-4 text-slate-400" />
          <input
            type="search"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="Filter pages by title, keyword, or URL..."
            aria-label="Filter scalable pages"
            className="ow-input bg-white pl-9 text-xs"
          />
        </div>
        {viewMode === "table" && (
          <select
            value={stageFilter}
            onChange={(e) =>
              setStageFilter(e.target.value as "all" | ScalablePageStage)
            }
            aria-label="Filter by stage"
            className="ow-select w-44 text-xs"
          >
            <option value="all">All Stages</option>
            {STAGES.map((st) => (
              <option key={st.id} value={st.id}>
                {st.label}
              </option>
            ))}
          </select>
        )}
      </div>

      {loading ? (
        <div className="rounded-xl border border-slate-200 bg-white p-10 text-center text-xs text-slate-500">
          Loading scalable landing pages...
        </div>
      ) : viewMode === "kanban" ? (
        <div className="grid grid-cols-1 gap-3 md:grid-cols-3 xl:grid-cols-6">
          {STAGES.map((stage) => {
            const stageItems = filteredItems.filter(
              (i) => i.stage === stage.id
            );
            return (
              <div
                key={stage.id}
                data-testid={`scalable-col-${stage.id}`}
                className={`flex min-h-[340px] flex-col rounded-xl border border-slate-200 border-t-4 ${stage.accentClass} bg-slate-50/70 p-2.5`}
              >
                <div className="mb-2.5 flex items-center justify-between">
                  <div>
                    <div className="text-xs font-bold text-slate-900">
                      {stage.label}
                    </div>
                    <div className="text-[10px] text-slate-500">
                      {stage.subtitle}
                    </div>
                  </div>
                  <span className="rounded-full bg-white px-2 py-0.5 text-[11px] font-semibold text-slate-700 ring-1 ring-slate-200">
                    {stageItems.length}
                  </span>
                </div>

                <div className="flex-1 space-y-2">
                  {stageItems.length === 0 ? (
                    <div className="rounded-lg border border-dashed border-slate-200 py-8 text-center text-[11px] text-slate-400">
                      Empty
                    </div>
                  ) : (
                    stageItems.map((item) => (
                      <div
                        key={item.id}
                        className="rounded-lg border border-slate-200 bg-white p-2.5 text-xs shadow-2xs"
                      >
                        <div className="font-semibold text-slate-900">
                          {item.title}
                        </div>
                        <div className="mt-1 truncate font-mono text-[10px] text-slate-500">
                          {item.url_or_path}
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px]">
                          <span className="rounded bg-slate-100 px-1.5 py-0.5 font-medium text-slate-700">
                            {item.hub_id}
                          </span>
                          <span className="rounded bg-indigo-50 px-1.5 py-0.5 font-medium text-[#4a3fd6]">
                            {item.status_label}
                          </span>
                        </div>
                        {item.gsc_clicks !== null && (
                          <div className="mt-1 text-[10px] text-slate-500">
                            GSC: {item.gsc_clicks} clicks ·{" "}
                            {item.gsc_impressions ?? 0} impr
                            {item.gsc_avg_position !== null
                              ? ` · pos ${item.gsc_avg_position.toFixed(1)}`
                              : ""}
                          </div>
                        )}
                        {item.needs_update_reason && (
                          <div className="mt-1 rounded bg-rose-50 px-1.5 py-0.5 text-[10px] text-rose-800">
                            {item.needs_update_reason}
                          </div>
                        )}
                        {renderItemActions(item)}
                      </div>
                    ))
                  )}
                </div>
              </div>
            );
          })}
        </div>
      ) : (
        <div className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xs">
          {filteredItems.length === 0 ? (
            <div className="p-10 text-center text-xs text-slate-500">
              No scalable landing pages match your filter.
            </div>
          ) : (
            <table className="w-full text-left text-xs">
              <thead className="border-b border-slate-200 bg-slate-50 text-[11px] uppercase text-slate-500">
                <tr>
                  <th className="px-4 py-3">Page / Term</th>
                  <th className="px-4 py-3">Hub</th>
                  <th className="px-4 py-3">URL / Path</th>
                  <th className="px-4 py-3">Stage</th>
                  <th className="px-4 py-3">GSC</th>
                  <th className="px-4 py-3 text-right">Actions</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100">
                {filteredItems.map((item) => (
                  <tr key={item.id} className="hover:bg-slate-50/70">
                    <td className="px-4 py-3 font-semibold text-slate-900">
                      <div>{item.title}</div>
                      {item.needs_update_reason && (
                        <div className="mt-0.5 text-[11px] font-normal text-rose-700">
                          {item.needs_update_reason}
                        </div>
                      )}
                    </td>
                    <td className="px-4 py-3">
                      <span className="rounded bg-slate-100 px-2 py-0.5 text-[11px] font-medium text-slate-700">
                        {item.hub_id}
                      </span>
                    </td>
                    <td className="px-4 py-3 font-mono text-[11px] text-slate-600">
                      {item.url_or_path}
                    </td>
                    <td className="px-4 py-3">
                      <span className="rounded-full bg-indigo-50 px-2.5 py-0.5 text-[11px] font-semibold text-[#4a3fd6]">
                        {item.status_label}
                      </span>
                    </td>
                    <td className="px-4 py-3 text-[11px] text-slate-600">
                      {item.gsc_clicks !== null
                        ? `${item.gsc_clicks} / ${item.gsc_impressions ?? 0}`
                        : "—"}
                    </td>
                    <td className="px-4 py-3 text-right">
                      {renderItemActions(item)}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </div>
      )}

      {/* Quick-Add Modal */}
      {showQuickAdd && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Quick Add Scalable Pages"
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-4"
        >
          <form
            onSubmit={handleQuickAddSubmit}
            className="w-full max-w-lg rounded-xl border border-slate-200 bg-white p-5 shadow-xl space-y-4"
          >
            <div className="flex items-center justify-between">
              <h2 className="text-sm font-semibold text-slate-900">
                Quick Add Scalable Landing Pages
              </h2>
              <button
                type="button"
                aria-label="Close quick add"
                onClick={() => setShowQuickAdd(false)}
                className="ow-btn-icon"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Hub
                </label>
                <select
                  value={quickHub}
                  onChange={(e) => {
                    const next = e.target.value as ContentCollection;
                    setQuickHub(next);
                    const matched = hubs.find((h) => h.hub_id === next);
                    if (matched) setQuickPrefix(matched.effective_path_prefix);
                  }}
                  className="ow-select mt-1"
                >
                  {hubs.map((h) => (
                    <option key={h.hub_id} value={h.hub_id}>
                      {h.label}
                    </option>
                  ))}
                </select>
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Target Path Prefix
                </label>
                <input
                  type="text"
                  value={quickPrefix}
                  onChange={(e) => setQuickPrefix(e.target.value)}
                  placeholder="/glossary/"
                  className="ow-input mt-1 font-mono text-xs"
                />
              </div>
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Terms / Topics (one per line)
              </label>
              <textarea
                rows={5}
                value={quickTerms}
                onChange={(e) => setQuickTerms(e.target.value)}
                placeholder={"What is Tax Nexus\nEconomic Nexus Thresholds\nSales Tax Exemption Certificate"}
                className="ow-textarea mt-1 text-xs"
              />
            </div>

            <div className="flex flex-wrap items-center justify-between gap-3">
              <label className="flex items-center gap-2 text-xs text-slate-700">
                <input
                  type="checkbox"
                  checked={quickSchedule}
                  onChange={(e) => setQuickSchedule(e.target.checked)}
                />
                Schedule onto Content Planner
              </label>
              {quickSchedule && (
                <input
                  type="date"
                  value={quickStartDate}
                  onChange={(e) => setQuickStartDate(e.target.value)}
                  className="ow-input w-40 text-xs"
                />
              )}
            </div>

            <div className="flex justify-end gap-2 pt-2">
              <button
                type="button"
                onClick={() => setShowQuickAdd(false)}
                className="ow-btn-secondary"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={addingTerms}
                className="ow-btn-primary"
              >
                {addingTerms ? "Adding..." : "Add Terms"}
              </button>
            </div>
          </form>
        </div>
      )}

      {/* CMS Schema & Routing Drawer */}
      {schemaHub && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="CMS Schema and Routing"
          className="fixed inset-0 z-50 flex justify-end bg-slate-900/40"
        >
          <div className="flex h-full w-full max-w-xl flex-col overflow-y-auto bg-white p-6 shadow-2xl space-y-5">
            <div className="flex items-start justify-between gap-3">
              <div>
                <h2 className="text-base font-semibold text-slate-900">
                  CMS Schema &amp; Routing
                </h2>
                <p className="text-xs text-slate-500">
                  Route this hub to a CMS collection and verify with your token
                  before publishing.
                </p>
              </div>
              <button
                type="button"
                aria-label="Close CMS schema drawer"
                onClick={() => setSchemaHub(null)}
                className="ow-btn-icon"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <form onSubmit={handleSaveRouting} className="space-y-3">
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Hub
                </label>
                <select
                  value={schemaHub}
                  onChange={(e) => {
                    const next = e.target.value as ContentCollection;
                    const found = hubs.find((h) => h.hub_id === next);
                    if (found) openSchemaDrawer(found);
                  }}
                  className="ow-select mt-1"
                >
                  {hubs.map((h) => (
                    <option key={h.hub_id} value={h.hub_id}>
                      {h.label} ({h.default_path_prefix})
                    </option>
                  ))}
                </select>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Target Path Prefix
                  </label>
                  <input
                    type="text"
                    value={routingPrefix}
                    onChange={(e) => setRoutingPrefix(e.target.value)}
                    placeholder="/glossary/"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    CMS Collection / Post Type Override
                  </label>
                  <input
                    type="text"
                    value={routingCollection}
                    onChange={(e) => setRoutingCollection(e.target.value)}
                    placeholder="e.g. glossary_terms"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
              </div>

              <div>
                <label className="block text-xs font-medium text-slate-700">
                  CMS Integration
                </label>
                <select
                  value={routingIntegrationId}
                  onChange={(e) => setRoutingIntegrationId(e.target.value)}
                  className="ow-select mt-1"
                >
                  <option value="">Default Workspace Publisher</option>
                  {integrations.map((intg) => (
                    <option key={intg.id} value={intg.id}>
                      {intg.name} ({intg.kind})
                    </option>
                  ))}
                </select>
              </div>

              <div className="flex flex-wrap items-center gap-2 pt-1">
                <button
                  type="submit"
                  disabled={savingRouting}
                  className="ow-btn-secondary"
                >
                  {savingRouting ? "Saving..." : "Save Routing"}
                </button>
                <button
                  type="button"
                  disabled={verifyingSchema}
                  onClick={() => void handleVerifySchema()}
                  className="ow-btn-primary"
                >
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${verifyingSchema ? "animate-spin" : ""}`}
                  />
                  {verifyingSchema
                    ? "Verifying with Token..."
                    : "Verify Schema With Token"}
                </button>
              </div>
            </form>

            {schemaReport && (
              <div className="space-y-4 rounded-xl border border-slate-200 bg-slate-50 p-4">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-xs font-semibold text-slate-900">
                    Target: {schemaReport.target_collection}
                  </span>
                  <span
                    className={`inline-flex items-center gap-1 rounded-full px-2.5 py-0.5 text-[11px] font-semibold ${
                      schemaReport.status === "verified"
                        ? "bg-emerald-100 text-emerald-800"
                        : schemaReport.status === "warning"
                          ? "bg-amber-100 text-amber-800"
                          : "bg-rose-100 text-rose-800"
                    }`}
                  >
                    {schemaReport.status === "verified" ? (
                      <CheckCircle2 className="h-3.5 w-3.5" />
                    ) : (
                      <AlertTriangle className="h-3.5 w-3.5" />
                    )}
                    {schemaReport.status}
                  </span>
                </div>

                <p className="text-xs text-slate-700">{schemaReport.summary}</p>

                {schemaReport.checks.length > 0 && (
                  <div className="space-y-1.5">
                    <div className="text-[11px] font-semibold uppercase tracking-wide text-slate-500">
                      Field Checks
                    </div>
                    {schemaReport.checks.map((chk) => (
                      <div
                        key={chk.field}
                        className="flex items-start justify-between gap-2 rounded-lg border border-slate-200 bg-white px-3 py-2 text-xs"
                      >
                        <div>
                          <span className="font-mono font-semibold text-slate-900">
                            {chk.field}
                          </span>
                          <div className="text-[11px] text-slate-600">
                            {chk.detail}
                          </div>
                        </div>
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10px] font-semibold ${
                            chk.status === "ok"
                              ? "bg-emerald-50 text-emerald-700"
                              : chk.status === "warning"
                                ? "bg-amber-50 text-amber-800"
                                : "bg-rose-50 text-rose-700"
                          }`}
                        >
                          {chk.status}
                        </span>
                      </div>
                    ))}
                  </div>
                )}

                {schemaReport.setup_instructions.length > 0 && (
                  <div className="space-y-1">
                    <div className="text-[11px] font-semibold uppercase tracking-wide text-slate-500">
                      Setup Instructions
                    </div>
                    <ol className="list-decimal space-y-1 pl-4 text-xs text-slate-700">
                      {schemaReport.setup_instructions.map((step, i) => (
                        <li key={i}>{step}</li>
                      ))}
                    </ol>
                  </div>
                )}

                {schemaReport.recommended_schema_snippet && (
                  <div className="space-y-1.5">
                    <div className="flex items-center justify-between">
                      <span className="text-[11px] font-semibold uppercase tracking-wide text-slate-500">
                        Recommended Schema Snippet
                      </span>
                      <button
                        type="button"
                        onClick={() => {
                          void navigator.clipboard?.writeText(
                            schemaReport.recommended_schema_snippet
                          );
                          setCopiedSnippet(true);
                        }}
                        className="inline-flex items-center gap-1 rounded border border-slate-200 bg-white px-2 py-0.5 text-[11px] font-medium text-slate-700 hover:bg-slate-100"
                      >
                        <Clipboard className="h-3 w-3" />
                        {copiedSnippet ? "Copied" : "Copy Schema"}
                      </button>
                    </div>
                    <pre className="max-h-60 overflow-auto rounded-lg bg-slate-900 p-3 font-mono text-[11px] text-slate-100">
                      {schemaReport.recommended_schema_snippet}
                    </pre>
                  </div>
                )}
              </div>
            )}

            {integrations.length === 0 && onNavigate && (
              <div className="rounded-lg border border-amber-200 bg-amber-50 p-3 text-xs text-amber-900">
                No CMS integration configured yet.{" "}
                <button
                  type="button"
                  onClick={() => onNavigate("settings", "publishing")}
                  className="inline-flex items-center gap-1 font-semibold underline"
                >
                  Open Publishing Settings
                  <ExternalLink className="h-3 w-3" />
                </button>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
}
