import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  FileEdit,
  RefreshCw,
  Send,
  ShieldAlert,
  X,
} from "lucide-react";
import {
  Article,
  formatError,
  ipc,
  parseFactAuditFailClosed,
} from "../lib/ipc";

interface BusinessFactsReviewModalProps {
  open: boolean;
  productName: string;
  articles: Article[];
  onClose: () => void;
  onOpenEditor: (article: Article) => void;
  onArticleUpdated: (article: Article) => void;
  onPublished?: (article: Article, message: string) => void;
}

export default function BusinessFactsReviewModal({
  open,
  productName,
  articles,
  onClose,
  onOpenEditor,
  onArticleUpdated,
  onPublished,
}: BusinessFactsReviewModalProps): React.ReactElement | null {
  const [selectedId, setSelectedId] = useState<string>("");
  const [reauditing, setReauditing] = useState<boolean>(false);
  const [publishing, setPublishing] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setErrorMessage(null);
    setStatusMessage(null);
    if (articles.length > 0 && !articles.some((a) => a.id === selectedId)) {
      setSelectedId(articles[0].id);
    }
  }, [open, articles, selectedId]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [open, onClose]);

  if (!open || articles.length === 0) return null;

  const active =
    articles.find((a) => a.id === selectedId) ?? articles[0];
  const factReport = parseFactAuditFailClosed(active.fact_audit_json);

  const handleReaudit = async () => {
    setErrorMessage(null);
    setStatusMessage(null);
    setReauditing(true);
    try {
      const updated = await ipc.reauditArticleFacts(active.id);
      onArticleUpdated(updated);
      const updatedAudit = parseFactAuditFailClosed(updated.fact_audit_json);
      if (updatedAudit.passed) {
        setStatusMessage(
          "Fact audit passed! This article is now Ready to publish."
        );
      } else {
        setStatusMessage(
          `Re-audit completed: ${updatedAudit.violations.length} violation(s) remain.`
        );
      }
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setReauditing(false);
    }
  };

  const handlePublish = async (force: boolean) => {
    setErrorMessage(null);
    setStatusMessage(null);
    setPublishing(true);
    try {
      const mode = active.status === "published" ? "update" : "create";
      const receipt = await ipc.publishArticle(active.id, null, mode, force);
      const refreshed = await ipc.getArticle(active.id);
      onArticleUpdated(refreshed);
      onPublished?.(refreshed, receipt.message);
      if (articles.length <= 1) {
        onClose();
      }
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setPublishing(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/50 p-4"
      role="dialog"
      aria-modal="true"
      aria-label="Business Facts Review"
    >
      <div className="flex max-h-[88vh] w-full max-w-2xl flex-col overflow-hidden rounded-2xl border border-slate-200 bg-white shadow-xl">
        {/* Header */}
        <div className="flex items-start justify-between gap-3 border-b border-slate-200 bg-amber-50/70 px-5 py-4">
          <div className="flex items-start gap-3">
            <div className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-amber-100 text-amber-800">
              <ShieldAlert className="h-5 w-5" />
            </div>
            <div>
              <h2 className="text-base font-bold text-slate-900">
                Business Facts Review Required
              </h2>
              <p className="mt-0.5 text-xs text-slate-600">
                {productName} has {articles.length} article
                {articles.length === 1 ? "" : "s"} paused in Human Review due to
                business-facts or publishing checks.
              </p>
            </div>
          </div>
          <button
            type="button"
            aria-label="Close Business Facts Review"
            onClick={onClose}
            className="rounded-lg p-1 text-slate-500 hover:bg-white hover:text-slate-800"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        {/* Selector if multiple blocked articles */}
        {articles.length > 1 && (
          <div className="flex gap-1.5 overflow-x-auto border-b border-slate-200 bg-slate-50 px-5 py-2.5">
            {articles.map((art) => (
              <button
                key={art.id}
                type="button"
                onClick={() => {
                  setSelectedId(art.id);
                  setErrorMessage(null);
                  setStatusMessage(null);
                }}
                className={`shrink-0 rounded-lg px-3 py-1.5 text-xs font-medium ${
                  art.id === active.id
                    ? "bg-[#4a3fd6] text-white"
                    : "border border-slate-200 bg-white text-slate-700 hover:bg-slate-100"
                }`}
              >
                {art.title.length > 36
                  ? `${art.title.slice(0, 36)}…`
                  : art.title}
              </button>
            ))}
          </div>
        )}

        {/* Body */}
        <div className="flex-1 space-y-4 overflow-y-auto p-5">
          <div>
            <div className="text-sm font-semibold text-slate-900">
              {active.title}
            </div>
            <div className="mt-0.5 text-xs text-slate-500">
              Keyword:{" "}
              <span className="font-medium text-slate-700">
                {active.keyword}
              </span>{" "}
              · Status:{" "}
              <span className="font-mono text-amber-800">{active.status}</span>
            </div>
          </div>

          {errorMessage && (
            <div
              role="alert"
              className="rounded-lg border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs font-medium text-rose-900"
            >
              {errorMessage}
            </div>
          )}

          {statusMessage && (
            <div className="flex items-center gap-2 rounded-lg border border-emerald-200 bg-emerald-50 px-3.5 py-2.5 text-xs font-medium text-emerald-900">
              <CheckCircle2 className="h-4 w-4 text-emerald-600" />
              {statusMessage}
            </div>
          )}

          {active.publish_error && (
            <div className="rounded-lg border border-rose-200 bg-rose-50/70 p-3 text-xs text-rose-900">
              <div className="font-semibold">Last Publish Error</div>
              <div className="mt-1">{active.publish_error}</div>
            </div>
          )}

          {factReport.violations.length === 0 ? (
            <div className="flex items-center gap-2 rounded-xl border border-emerald-200 bg-emerald-50 p-3.5 text-xs text-emerald-900">
              <CheckCircle2 className="h-4 w-4 text-emerald-600" />
              All Business Knowledge checks are now passing for this article.
            </div>
          ) : (
            <div className="space-y-2.5">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-slate-800">
                <AlertTriangle className="h-3.5 w-3.5 text-amber-600" />
                {factReport.violations.length} Business Fact Issue
                {factReport.violations.length === 1 ? "" : "s"}
              </div>
              {factReport.violations.map((v, idx) => (
                <div
                  key={idx}
                  className="rounded-xl border border-amber-200 bg-amber-50/80 p-3 text-xs"
                >
                  {v.quote && (
                    <div className="font-semibold text-slate-900">
                      &ldquo;{v.quote}&rdquo;
                    </div>
                  )}
                  <div className="mt-1 text-amber-900">{v.explanation}</div>
                  {v.fix && (
                    <div className="mt-1.5 rounded-md bg-white/80 px-2.5 py-1.5 text-[11px] font-medium text-emerald-900">
                      Suggested fix: {v.fix}
                    </div>
                  )}
                </div>
              ))}
            </div>
          )}
        </div>

        {/* Footer Actions */}
        <div className="flex flex-wrap items-center justify-between gap-2.5 border-t border-slate-200 bg-slate-50 px-5 py-3.5">
          <button
            type="button"
            onClick={() => {
              onClose();
              onOpenEditor(active);
            }}
            className="ow-btn-secondary"
          >
            <FileEdit className="h-3.5 w-3.5" />
            Open &amp; Fix in Editor
          </button>

          <div className="flex flex-wrap items-center gap-2">
            <button
              type="button"
              disabled={reauditing || publishing}
              onClick={() => void handleReaudit()}
              className="ow-btn-subtle"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${reauditing ? "animate-spin" : ""}`}
              />
              {reauditing ? "Re-auditing..." : "Re-run Fact Audit"}
            </button>

            {factReport.passed ? (
              <button
                type="button"
                disabled={publishing || reauditing}
                onClick={() => void handlePublish(false)}
                className="ow-btn-primary"
              >
                <Send className="h-3.5 w-3.5" />
                {publishing ? "Publishing..." : "Publish Now"}
              </button>
            ) : (
              <button
                type="button"
                disabled={publishing || reauditing}
                onClick={() => void handlePublish(true)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-amber-600 px-3.5 py-2 text-xs font-semibold text-white shadow-xs hover:bg-amber-700 disabled:opacity-50"
              >
                <Send className="h-3.5 w-3.5" />
                {publishing
                  ? "Force Pushing..."
                  : "Force Push (Okay, go ahead and publish)"}
              </button>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
