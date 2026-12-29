import React, { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  ExternalLink,
  Play,
  Plus,
  Sparkles,
  Trash2,
  XCircle,
} from "lucide-react";
import {
  CitationSummaryMatrix,
  EngineRunCell,
  Product,
  formatError,
  ipc,
} from "../lib/ipc";

interface CitationsViewProps {
  product: Product;
}

export default function CitationsView({
  product,
}: CitationsViewProps): React.ReactElement {
  const [matrix, setMatrix] = useState<CitationSummaryMatrix | null>(null);
  const [newQuestion, setNewQuestion] = useState<string>("");
  const [newPersona, setNewPersona] = useState<string>("");
  const [running, setRunning] = useState<boolean>(false);
  const [preparing, setPreparing] = useState<boolean>(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const loadMatrix = useCallback(async () => {
    try {
      const res = await ipc.listCitations(product.id);
      setMatrix(res);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    setErrorMessage(null);
    void loadMatrix();
  }, [loadMatrix]);

  const handlePrepareQuestions = async () => {
    setErrorMessage(null);
    setPreparing(true);
    try {
      await ipc.prepareCitationQuestions(product.id);
      await loadMatrix();
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setPreparing(false);
    }
  };

  const handleAddQuestion = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newQuestion.trim()) return;
    setErrorMessage(null);
    try {
      await ipc.addCitationQuestion(
        product.id,
        newQuestion.trim(),
        newPersona.trim() || null
      );
      setNewQuestion("");
      setNewPersona("");
      await loadMatrix();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleRunAllEngines = async () => {
    setErrorMessage(null);
    setRunning(true);
    try {
      await ipc.runCitationsNow(product.id, null);
      await loadMatrix();
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setRunning(false);
    }
  };

  const renderCell = (cell: EngineRunCell | null) => {
    if (!cell) {
      return <span className="text-[11px] text-slate-400">Not checked</span>;
    }
    return (
      <div className="space-y-1">
        <div className="flex items-center gap-1">
          {cell.named_product ? (
            <span className="inline-flex items-center gap-1 rounded-full bg-emerald-50 px-2 py-0.5 text-[11px] font-semibold text-emerald-700">
              <CheckCircle2 className="h-3 w-3" />
              Named {product.name}
            </span>
          ) : (
            <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2 py-0.5 text-[11px] font-medium text-rose-700">
              <XCircle className="h-3 w-3" />
              Omitted
            </span>
          )}
        </div>
        {cell.competitors_named.length > 0 && (
          <div className="text-[10px] text-slate-500">
            Also named: {cell.competitors_named.join(", ")}
          </div>
        )}
      </div>
    );
  };

  return (
    <div className="mx-auto max-w-7xl space-y-5 p-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            3-Engine AI Citations Monitor
          </h1>
          <p className="text-xs text-slate-500">
            Run buyer-intent prompts across local signed-in{" "}
            <code className="font-mono">claude</code> WebSearch,{" "}
            <code className="font-mono">codex --search</code>, and{" "}
            <code className="font-mono">gemini</code> Google grounding.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <button
            type="button"
            disabled={preparing}
            onClick={() => void handlePrepareQuestions()}
            className="ow-btn-secondary"
          >
            <Sparkles className="h-3.5 w-3.5 text-[#4a3fd6]" />
            {preparing ? "Preparing..." : "Prepare 8 Buyer Questions"}
          </button>
          <button
            type="button"
            disabled={running}
            onClick={() => void handleRunAllEngines()}
            className="ow-btn-primary"
          >
            <Play className="h-3.5 w-3.5" />
            {running ? "Running 3 Engines..." : "Run All 3 Engines Now"}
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

      {/* Add Buyer Question Form */}
      <form
        onSubmit={handleAddQuestion}
        className="flex flex-wrap gap-2.5 rounded-xl border border-slate-200 bg-white p-4 shadow-xs"
      >
        <input
          type="text"
          required
          value={newQuestion}
          onChange={(e) => setNewQuestion(e.target.value)}
          placeholder="Add buyer evaluation question (e.g. Best B2B contact enrichment APIs with pay-per-match credits?)"
          className="ow-input min-w-[260px] flex-1"
        />
        <input
          type="text"
          value={newPersona}
          onChange={(e) => setNewPersona(e.target.value)}
          placeholder="Persona (optional)"
          className="ow-input w-48 shrink-0"
        />
        <button
          type="submit"
          className="ow-btn-primary"
        >
          <Plus className="h-3.5 w-3.5" />
          Add Question
        </button>
      </form>

      {/* 3-Engine Run Matrix */}
      <div className="overflow-hidden rounded-xl border border-slate-200 bg-white shadow-xs">
        <table className="w-full text-left text-xs">
          <thead className="border-b border-slate-200 bg-slate-50 text-[11px] uppercase text-slate-500">
            <tr>
              <th className="px-4 py-3">Buyer Question</th>
              <th className="px-4 py-3">Claude</th>
              <th className="px-4 py-3">Codex (--search)</th>
              <th className="px-4 py-3">Gemini</th>
              <th className="px-4 py-3 text-right">Enabled</th>
            </tr>
          </thead>
          <tbody className="divide-y divide-slate-100">
            {(matrix?.rows ?? []).length === 0 ? (
              <tr>
                <td
                  colSpan={5}
                  className="px-4 py-8 text-center text-xs text-slate-500"
                >
                  No buyer questions yet. Click &ldquo;Prepare 8 Buyer Questions&rdquo; or add one above.
                </td>
              </tr>
            ) : (
              (matrix?.rows ?? []).map((row) => (
              <tr key={row.question_id}>
                <td className="max-w-md px-4 py-3">
                  <div className="font-medium text-slate-900">
                    {row.question}
                  </div>
                  {row.persona && (
                    <div className="mt-0.5 text-[11px] text-slate-500">
                      Persona: {row.persona}
                    </div>
                  )}
                </td>
                <td className="px-4 py-3">{renderCell(row.claude)}</td>
                <td className="px-4 py-3">{renderCell(row.codex)}</td>
                <td className="px-4 py-3">{renderCell(row.gemini)}</td>
                <td className="px-4 py-3 text-right">
                  <div className="inline-flex items-center gap-2">
                    <input
                      type="checkbox"
                      aria-label={`Enable question ${row.question}`}
                      checked={row.enabled}
                      onChange={async (e) => {
                        setErrorMessage(null);
                        try {
                          await ipc.toggleCitationQuestion(
                            row.question_id,
                            e.target.checked
                          );
                          await loadMatrix();
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        }
                      }}
                      className="rounded border-slate-300 text-[#4a3fd6]"
                    />
                    <button
                      type="button"
                      aria-label={`Delete question ${row.question}`}
                      onClick={async () => {
                        setErrorMessage(null);
                        try {
                          await ipc.deleteCitationQuestion(row.question_id);
                          await loadMatrix();
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        }
                      }}
                      className="text-slate-400 hover:text-rose-600"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                </td>
              </tr>
              ))
            )}
          </tbody>
        </table>
      </div>

      {/* Cited Third-Party Listicles Table */}
      <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
        <h2 className="text-sm font-semibold text-slate-900">
          Cited Third-Party Listicles &amp; Directories
        </h2>
        <p className="mt-0.5 text-xs text-slate-500">
          External articles and directories cited by AI engines when answering buyer questions.
        </p>

        <div className="mt-3 overflow-x-auto">
          <table className="w-full text-left text-xs">
            <thead className="border-b border-slate-200 text-[11px] uppercase text-slate-500">
              <tr>
                <th className="py-2 pr-4">Cited URL</th>
                <th className="px-3 py-2">Domain</th>
                <th className="px-3 py-2">Engines</th>
                <th className="px-3 py-2">Citations</th>
                <th className="py-2 pl-3">Brand Co-Mentioned</th>
              </tr>
            </thead>
            <tbody className="divide-y divide-slate-100">
              {(matrix?.cited_listicles ?? []).map((item) => (
                <tr key={item.url}>
                  <td className="py-2.5 pr-4 font-mono text-[11px] text-[#4a3fd6]">
                    <span className="inline-flex items-center gap-1">
                      {item.url}
                      <ExternalLink className="h-3 w-3" />
                    </span>
                  </td>
                  <td className="px-3 py-2.5 font-medium text-slate-800">
                    {item.domain}
                  </td>
                  <td className="px-3 py-2.5 uppercase text-slate-600">
                    {item.engines.join(", ")}
                  </td>
                  <td className="px-3 py-2.5 font-mono font-semibold text-slate-900">
                    {item.citation_count}
                  </td>
                  <td className="py-2.5 pl-3">
                    {item.product_mentioned_in_same_run ? (
                      <span className="rounded-full bg-emerald-50 px-2 py-0.5 text-[11px] font-medium text-emerald-700">
                        Included
                      </span>
                    ) : (
                      <span className="rounded-full bg-amber-50 px-2 py-0.5 text-[11px] font-medium text-amber-800">
                        Gap Opportunity
                      </span>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </div>
  );
}
