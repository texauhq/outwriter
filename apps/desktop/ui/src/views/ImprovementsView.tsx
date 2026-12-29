import React, { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  Download,
  FileDiff,
  RefreshCw,
  Send,
  Sparkles,
} from "lucide-react";
import {
  ImprovementOpportunityType,
  ImprovementTask,
  Product,
  RewriteBrief,
  formatError,
  ipc,
} from "../lib/ipc";

interface ImprovementsViewProps {
  product: Product;
}

export default function ImprovementsView({
  product,
}: ImprovementsViewProps): React.ReactElement {
  const [tasks, setTasks] = useState<ImprovementTask[]>([]);
  const [filter, setFilter] = useState<ImprovementOpportunityType | "all">(
    "all"
  );
  const [selectedId, setSelectedId] = useState<string>("");
  const [baselineDraft, setBaselineDraft] = useState<string>("");
  const [statusToast, setStatusToast] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  const loadTasks = useCallback(async () => {
    try {
      const list = await ipc.listImprovements(product.id);
      setTasks(list);
      setSelectedId((prev) => {
        if (prev && list.some((t) => t.id === prev)) return prev;
        return list[0]?.id ?? "";
      });
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    setErrorMessage(null);
    void loadTasks();
  }, [loadTasks]);

  const activeTask =
    tasks.find((t) => t.id === selectedId) ?? tasks[0] ?? null;

  useEffect(() => {
    setBaselineDraft(activeTask?.baseline_markdown ?? "");
  }, [activeTask?.id, activeTask?.baseline_markdown]);

  const parsedBrief: RewriteBrief | null = (() => {
    if (!activeTask?.rewrite_brief_json) return null;
    try {
      return JSON.parse(activeTask.rewrite_brief_json) as RewriteBrief;
    } catch {
      return null;
    }
  })();

  const filteredTasks = tasks.filter(
    (t) => filter === "all" || t.opportunity_type === filter
  );

  const handleDiscover = async () => {
    setErrorMessage(null);
    setBusy(true);
    try {
      const discovered = await ipc.discoverImprovements(product.id);
      setTasks(discovered);
      if (discovered[0] && !selectedId) setSelectedId(discovered[0].id);
      setStatusToast(
        `Discovered ${discovered.length} GSC improvement candidates.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleBackfillHtml = async () => {
    if (!activeTask) return;
    setErrorMessage(null);
    setBusy(true);
    try {
      const updated = await ipc.backfillImprovementBaseline(activeTask.id);
      setTasks((prev) =>
        prev.map((t) => (t.id === updated.id ? updated : t))
      );
      setBaselineDraft(updated.baseline_markdown ?? "");
      setStatusToast("Extracted live <article> HTML into clean GFM Markdown.");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveBaseline = async () => {
    if (!activeTask) return;
    setErrorMessage(null);
    setBusy(true);
    try {
      const updated = await ipc.updateImprovementBaseline(
        activeTask.id,
        baselineDraft
      );
      setTasks((prev) => prev.map((t) => (t.id === updated.id ? updated : t)));
      setStatusToast("Saved baseline Markdown edits.");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleGenerateBrief = async () => {
    if (!activeTask) return;
    setErrorMessage(null);
    setBusy(true);
    try {
      const brief = await ipc.generateImprovementBrief(activeTask.id);
      const updated = await ipc.updateImprovementBrief(activeTask.id, brief);
      setTasks((prev) =>
        prev.map((t) => (t.id === updated.id ? updated : t))
      );
      setStatusToast(
        "Generated structured RewriteBrief from GSC queries & facts."
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleExecuteRewrite = async () => {
    if (!activeTask) return;
    setErrorMessage(null);
    setBusy(true);
    try {
      const updated = await ipc.executeImprovement(activeTask.id);
      setTasks((prev) =>
        prev.map((t) => (t.id === updated.id ? updated : t))
      );
      setStatusToast("Generated fact-grounded rewrite ready for diff review.");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  const handleApproveAndPush = async () => {
    if (!activeTask) return;
    setErrorMessage(null);
    setBusy(true);
    try {
      const receipt = await ipc.approveImprovement(activeTask.id);
      await loadTasks();
      setStatusToast(receipt.message);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="mx-auto max-w-7xl space-y-5 p-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            GSC Article Improvements
          </h1>
          <p className="text-xs text-slate-500">
            Detect striking-distance &amp; low-CTR blog URLs, backfill live HTML to Markdown, preview diffs, and push{" "}
            <code className="rounded bg-slate-100 px-1 py-0.5 font-mono">
              update_article
            </code>{" "}
            keyed by slug.
          </p>
        </div>

        <button
          type="button"
          disabled={busy}
          onClick={() => void handleDiscover()}
          className="ow-btn-primary"
        >
          <RefreshCw className={`h-3.5 w-3.5 ${busy ? "animate-spin" : ""}`} />
          Discover Candidates
        </button>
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

      {statusToast && (
        <div className="flex items-center gap-2 rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2.5 text-xs font-medium text-emerald-900">
          <CheckCircle2 className="h-4 w-4 text-emerald-600" />
          {statusToast}
        </div>
      )}

      {/* Opportunity Filter Chips */}
      <div className="flex flex-wrap gap-1.5">
        {(
          [
            ["all", "All Candidates"],
            ["striking_distance", "Striking Distance"],
            ["low_ctr", "Low CTR"],
            ["content_decay", "Content Decay"],
          ] as const
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            onClick={() => setFilter(key)}
            className={`rounded-full px-3 py-1 text-xs font-medium ${
              filter === key
                ? "bg-[#4a3fd6] text-white"
                : "bg-white text-slate-600 ring-1 ring-slate-200 hover:bg-slate-50"
            }`}
          >
            {label}
          </button>
        ))}
      </div>

      <div className="grid grid-cols-1 gap-5 lg:grid-cols-12">
        {/* Candidate Inbox Column */}
        <div className="space-y-2.5 lg:col-span-4">
          {filteredTasks.length === 0 ? (
            <div className="rounded-xl border border-slate-200 bg-white p-6 text-center text-xs text-slate-500">
              No improvement candidates yet. Sync GSC and click Discover Candidates.
            </div>
          ) : (
            filteredTasks.map((task) => {
              const selected = activeTask?.id === task.id;
              return (
                <button
                  key={task.id}
                  type="button"
                  onClick={() => setSelectedId(task.id)}
                  className={`w-full rounded-xl border p-3.5 text-left transition-all ${
                    selected
                      ? "border-[#4a3fd6] bg-white ring-2 ring-[#4a3fd6]/15"
                      : "border-slate-200 bg-white hover:border-slate-300"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="rounded-full bg-amber-50 px-2 py-0.5 text-[10px] font-semibold uppercase text-amber-800">
                      {task.opportunity_type.replace("_", " ")}
                    </span>
                    <span className="rounded-full bg-slate-100 px-2 py-0.5 font-mono text-[10px] font-medium text-slate-700">
                      {task.status}
                    </span>
                  </div>
                  <div className="mt-2 truncate text-sm font-semibold text-slate-900">
                    /{task.slug}
                  </div>
                  <div className="mt-0.5 truncate text-[11px] text-slate-500">
                    {task.page_url}
                  </div>
                  <div className="mt-2 text-xs font-medium text-emerald-700">
                    +{task.projected_clicks} projected monthly clicks
                  </div>
                </button>
              );
            })
          )}
        </div>

        {/* Detail, RewriteBrief & Side-by-Side Diff Column */}
        <div className="space-y-4 lg:col-span-8">
          {activeTask ? (
            <>
              {/* Action Toolbar */}
              <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="min-w-0">
                    <div className="truncate text-sm font-semibold text-slate-900">
                      {activeTask.rewritten_title || `/${activeTask.slug}`}
                    </div>
                    <div className="mt-0.5 text-xs text-slate-500">
                      Slug:{" "}
                      <code className="font-mono text-slate-700">
                        {activeTask.slug}
                      </code>
                    </div>
                  </div>
                  <span className="shrink-0 rounded-full bg-indigo-50 px-2.5 py-1 font-mono text-[11px] font-semibold text-[#4a3fd6]">
                    {activeTask.status}
                  </span>
                </div>

                <div className="flex flex-wrap items-center gap-2 border-t border-slate-100 pt-3">
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleBackfillHtml()}
                    className="ow-btn-secondary"
                  >
                    <Download className="h-3.5 w-3.5" />
                    Backfill Live HTML → Markdown
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleGenerateBrief()}
                    className="ow-btn-secondary"
                  >
                    <Sparkles className="h-3.5 w-3.5 text-[#4a3fd6]" />
                    Generate Brief
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleExecuteRewrite()}
                    className="ow-btn-subtle"
                  >
                    <FileDiff className="h-3.5 w-3.5" />
                    Run Rewrite
                  </button>
                  <button
                    type="button"
                    disabled={busy}
                    onClick={() => void handleApproveAndPush()}
                    className="ow-btn-primary"
                  >
                    <Send className="h-3.5 w-3.5" />
                    Approve &amp; Push (update_article)
                  </button>
                </div>
              </div>

              {/* Structured RewriteBrief Card */}
              {parsedBrief && (
                <div className="rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
                  <div className="flex items-center justify-between">
                    <h2 className="text-xs font-semibold uppercase tracking-wider text-slate-500">
                      Structured Rewrite Brief · Target: {parsedBrief.target_keyword}
                    </h2>
                  </div>
                  <p className="mt-1.5 text-xs text-slate-700">
                    <span className="font-semibold">Diagnosis:</span>{" "}
                    {parsedBrief.diagnosis}
                  </p>
                  <div className="mt-3 grid grid-cols-1 gap-3 text-xs md:grid-cols-2">
                    <div className="rounded-lg bg-slate-50 p-2.5">
                      <div className="font-semibold text-slate-800">
                        Recommended Title &amp; Meta
                      </div>
                      <div className="mt-1 font-medium text-slate-900">
                        {parsedBrief.recommended_title}
                      </div>
                      <div className="mt-1 text-[11px] text-slate-600">
                        {parsedBrief.recommended_meta_description}
                      </div>
                    </div>
                    <div className="rounded-lg bg-slate-50 p-2.5">
                      <div className="font-semibold text-slate-800">
                        Sections to Add / Fact Grounding
                      </div>
                      <ul className="mt-1 list-disc space-y-0.5 pl-4 text-[11px] text-slate-600">
                        {parsedBrief.sections_to_add_or_expand.map((s, i) => (
                          <li key={i}>{s}</li>
                        ))}
                        {parsedBrief.fact_grounding_notes.map((f, i) => (
                          <li key={`f-${i}`} className="text-[#4a3fd6]">
                            Fact: {f}
                          </li>
                        ))}
                      </ul>
                    </div>
                  </div>
                </div>
              )}

              {/* Side-by-Side Baseline vs Rewritten Markdown Diff */}
              <div
                data-testid="improvements-diff-panel"
                className="grid grid-cols-1 gap-4 md:grid-cols-2"
              >
                <div className="flex flex-col rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
                  <div className="mb-2 flex items-center justify-between">
                    <span className="text-xs font-semibold text-slate-700">
                      Baseline Markdown (Editable)
                    </span>
                    <button
                      type="button"
                      onClick={() => void handleSaveBaseline()}
                      className="text-xs font-medium text-[#4a3fd6] hover:underline"
                    >
                      Save Baseline
                    </button>
                  </div>
                  <textarea
                    aria-label="Baseline Markdown"
                    rows={14}
                    value={baselineDraft}
                    onChange={(e) => setBaselineDraft(e.target.value)}
                    className="w-full flex-1 rounded-lg border border-slate-200 bg-slate-50 p-3 font-mono text-xs leading-relaxed text-slate-800 focus:border-[#4a3fd6] focus:bg-white focus:outline-none"
                  />
                </div>

                <div className="flex flex-col rounded-xl border border-emerald-200 bg-white p-4 shadow-xs">
                  <div className="mb-2 flex items-center justify-between">
                    <span className="text-xs font-semibold text-emerald-800">
                      Rewritten GFM Markdown (Diff Preview)
                    </span>
                    <span className="rounded bg-emerald-50 px-2 py-0.5 text-[10px] font-semibold text-emerald-700">
                      Fact-Grounded
                    </span>
                  </div>
                  <pre className="max-h-[340px] flex-1 overflow-auto rounded-lg border border-emerald-100 bg-emerald-50/30 p-3 font-mono text-xs leading-relaxed whitespace-pre-wrap text-slate-900">
                    {activeTask.rewritten_markdown ||
                      "Click 'Run Rewrite' to generate the updated Markdown draft."}
                  </pre>
                </div>
              </div>
            </>
          ) : null}
        </div>
      </div>
    </div>
  );
}
