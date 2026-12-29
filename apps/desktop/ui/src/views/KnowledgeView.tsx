import React, { useCallback, useEffect, useState } from "react";
import {
  Check,
  Edit3,
  Globe,
  Plus,
  RefreshCw,
  Search,
  Trash2,
  X,
} from "lucide-react";
import {
  ALL_FACT_CATEGORIES,
  FACT_CATEGORY_META,
  FactCategory,
  KnowledgeFact,
  KnowledgeSource,
  KnowledgeSourceType,
  Product,
  formatError,
  ipc,
} from "../lib/ipc";

interface KnowledgeViewProps {
  product: Product;
}

export default function KnowledgeView({
  product,
}: KnowledgeViewProps): React.ReactElement {
  const [tab, setTab] = useState<"facts" | "sources">("facts");
  const [facts, setFacts] = useState<KnowledgeFact[]>([]);
  const [sources, setSources] = useState<KnowledgeSource[]>([]);
  const [selectedCategory, setSelectedCategory] = useState<FactCategory | "all">(
    "all"
  );
  const [enabledOnly, setEnabledOnly] = useState<boolean>(false);
  const [searchQuery, setSearchQuery] = useState<string>("");

  // Add Fact state
  const [showAddFact, setShowAddFact] = useState<boolean>(false);
  const [newFactCat, setNewFactCat] = useState<FactCategory>("offer_prices");
  const [newFactClaim, setNewFactClaim] = useState<string>("");

  // Inline Edit Fact state
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editCat, setEditCat] = useState<FactCategory>("offer_prices");
  const [editClaim, setEditClaim] = useState<string>("");

  // Add Source & Re-Read state
  const [sourceType, setSourceType] = useState<KnowledgeSourceType>("link");
  const [sourceTitle, setSourceTitle] = useState<string>("");
  const [sourceUrlOrPath, setSourceUrlOrPath] = useState<string>("");
  const [sourceRawText, setSourceRawText] = useState<string>("");
  const [busyMessage, setBusyMessage] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const loadFacts = useCallback(async () => {
    try {
      const list = await ipc.listFacts(
        product.id,
        selectedCategory === "all" ? null : selectedCategory,
        enabledOnly,
        searchQuery || null
      );
      setFacts(list);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id, selectedCategory, enabledOnly, searchQuery]);

  const loadSources = useCallback(async () => {
    try {
      const list = await ipc.listKnowledgeSources(product.id);
      setSources(list);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    setErrorMessage(null);
    void loadFacts();
    void loadSources();
  }, [loadFacts, loadSources]);

  const handleToggleFact = async (fact: KnowledgeFact) => {
    setErrorMessage(null);
    try {
      const updated = await ipc.toggleFact(fact.id, !fact.enabled);
      setFacts((prev) => prev.map((f) => (f.id === fact.id ? updated : f)));
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleAddFact = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newFactClaim.trim()) return;
    setErrorMessage(null);
    try {
      await ipc.upsertFact({
        product_id: product.id,
        category: newFactCat,
        claim_text: newFactClaim.trim(),
        enabled: true,
      });
      setNewFactClaim("");
      setShowAddFact(false);
      await loadFacts();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleSaveInlineEdit = async (factId: string, enabled: boolean) => {
    if (!editClaim.trim()) return;
    setErrorMessage(null);
    try {
      const saved = await ipc.upsertFact({
        id: factId,
        product_id: product.id,
        category: editCat,
        claim_text: editClaim.trim(),
        enabled,
      });
      setFacts((prev) => prev.map((f) => (f.id === factId ? saved : f)));
      setEditingId(null);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleDeleteFact = async (factId: string) => {
    setErrorMessage(null);
    try {
      await ipc.deleteFact(factId);
      setFacts((prev) => prev.filter((f) => f.id !== factId));
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleRereadWebsite = async () => {
    setErrorMessage(null);
    setBusyMessage(
      `Crawling ${product.website_url} and extracting atomic facts...`
    );
    try {
      const summary = await ipc.rereadWebsite(product.id, false);
      setBusyMessage(
        `Re-read complete: ${summary.pages_ingested}/${summary.pages_discovered} pages ingested, +${summary.facts_added} new facts.`
      );
      await Promise.all([loadSources(), loadFacts()]);
    } catch (err) {
      setBusyMessage(null);
      setErrorMessage(formatError(err));
    }
  };

  const handleIngestSource = async (e: React.FormEvent) => {
    e.preventDefault();
    setErrorMessage(null);
    setBusyMessage("Ingesting source and extracting facts...");
    try {
      const summary = await ipc.ingestKnowledgeSource({
        id: null,
        product_id: product.id,
        source_type: sourceType,
        title: sourceTitle.trim() || null,
        url_or_path:
          sourceType === "pasted_text" ? null : sourceUrlOrPath.trim() || null,
        raw_text:
          sourceType === "pasted_text" ? sourceRawText.trim() || null : null,
        force: true,
      });
      setSourceTitle("");
      setSourceUrlOrPath("");
      setSourceRawText("");
      setBusyMessage(
        `Ingested "${summary.source.title}" (+${summary.facts_added} facts added).`
      );
      await Promise.all([loadSources(), loadFacts()]);
    } catch (err) {
      setBusyMessage(null);
      setErrorMessage(formatError(err));
    }
  };

  return (
    <div className="mx-auto max-w-6xl space-y-5 p-6">
      {/* Header */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Business Knowledge
          </h1>
          <p className="text-xs text-slate-500">
            Atomic factual claims across 9 categories ground every draft and cross-model fact audit for{" "}
            <span className="font-medium text-slate-700">{product.name}</span>.
          </p>
        </div>

        <div className="flex items-center gap-2">
          <div className="inline-flex rounded-lg border border-slate-200 bg-white p-0.5">
            <button
              type="button"
              onClick={() => setTab("facts")}
              className={`rounded-md px-3 py-1.5 text-xs font-medium ${
                tab === "facts"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              Atomic Facts ({facts.length})
            </button>
            <button
              type="button"
              onClick={() => setTab("sources")}
              className={`rounded-md px-3 py-1.5 text-xs font-medium ${
                tab === "sources"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              Sources ({sources.length})
            </button>
          </div>
          <button
            type="button"
            onClick={handleRereadWebsite}
            className={
              sources.length === 0 && facts.length === 0
                ? "ow-btn-primary"
                : "ow-btn-secondary"
            }
          >
            <RefreshCw className="h-3.5 w-3.5" />
            {sources.length === 0 && facts.length === 0
              ? "Crawl Website"
              : "Re-Read Website"}
          </button>
          {tab === "facts" && (
            <button
              type="button"
              onClick={() => setShowAddFact((v) => !v)}
              className={
                sources.length === 0 && facts.length === 0
                  ? "ow-btn-secondary"
                  : "ow-btn-primary"
              }
            >
              <Plus className="h-3.5 w-3.5" />
              Add Fact
            </button>
          )}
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

      {busyMessage && (
        <div className="flex items-center justify-between rounded-lg border border-indigo-200 bg-indigo-50 px-4 py-2.5 text-xs text-indigo-900">
          <span>{busyMessage}</span>
          <button
            type="button"
            onClick={() => setBusyMessage(null)}
            className="text-indigo-600 hover:text-indigo-900"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {tab === "facts" ? (
        <div className="space-y-4">
          {/* 9-Category Filter Bar */}
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => setSelectedCategory("all")}
              className={`rounded-full px-3 py-1 text-xs font-medium transition-colors ${
                selectedCategory === "all"
                  ? "bg-slate-900 text-white"
                  : "bg-white text-slate-600 ring-1 ring-slate-200 hover:bg-slate-100"
              }`}
            >
              All Categories
            </button>
            {ALL_FACT_CATEGORIES.map((cat) => {
              const meta = FACT_CATEGORY_META[cat];
              const active = selectedCategory === cat;
              return (
                <button
                  key={cat}
                  type="button"
                  onClick={() => setSelectedCategory(cat)}
                  className={`inline-flex items-center gap-1.5 rounded-full px-3 py-1 text-xs font-medium ring-1 transition-all ${
                    active
                      ? `${meta.badgeClass} ring-2`
                      : "bg-white text-slate-600 ring-slate-200 hover:bg-slate-50"
                  }`}
                >
                  <span className={`h-1.5 w-1.5 rounded-full ${meta.dotClass}`} />
                  {meta.label}
                </button>
              );
            })}
          </div>

          {/* Search & Enabled Filter */}
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white p-3">
            <div className="relative flex-1">
              <Search className="pointer-events-none absolute top-2.5 left-3 h-4 w-4 text-slate-400" />
              <input
                type="search"
                value={searchQuery}
                onChange={(e) => setSearchQuery(e.target.value)}
                placeholder="Search product facts, pricing, or claims..."
                aria-label="Search Business Knowledge facts"
                className="w-full rounded-lg border border-slate-200 bg-slate-50 py-1.5 pr-3 pl-9 text-xs text-slate-900 focus:border-[#4a3fd6] focus:bg-white focus:outline-none"
              />
            </div>
            <label className="inline-flex items-center gap-2 text-xs font-medium text-slate-600">
              <input
                type="checkbox"
                checked={enabledOnly}
                onChange={(e) => setEnabledOnly(e.target.checked)}
                className="rounded border-slate-300 text-[#4a3fd6]"
              />
              Enabled facts only
            </label>
          </div>

          {/* Add Fact Form */}
          {showAddFact && (
            <form
              onSubmit={handleAddFact}
              className="rounded-xl border border-[#4a3fd6]/30 bg-white p-4 shadow-xs"
            >
              <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
                <div className="md:col-span-4">
                  <label
                    htmlFor="new-fact-category"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Category
                  </label>
                  <select
                    id="new-fact-category"
                    value={newFactCat}
                    onChange={(e) =>
                      setNewFactCat(e.target.value as FactCategory)
                    }
                    className="ow-select mt-1"
                  >
                    {ALL_FACT_CATEGORIES.map((c) => (
                      <option key={c} value={c}>
                        {FACT_CATEGORY_META[c].label}
                      </option>
                    ))}
                  </select>
                </div>
                <div className="md:col-span-8">
                  <label
                    htmlFor="new-fact-claim"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Atomic Factual Claim
                  </label>
                  <div className="mt-1 flex gap-2">
                    <input
                      id="new-fact-claim"
                      type="text"
                      required
                      value={newFactClaim}
                      onChange={(e) => setNewFactClaim(e.target.value)}
                      placeholder="e.g. Verified work email enrichment costs 1 credit per resolved contact."
                      className="ow-input flex-1"
                    />
                    <button
                      type="submit"
                      className="ow-btn-primary"
                    >
                      Save Fact
                    </button>
                  </div>
                </div>
              </div>
            </form>
          )}

          {/* Facts List */}
          <div className="divide-y divide-slate-100 rounded-xl border border-slate-200 bg-white shadow-xs">
            {facts.length === 0 ? (
              sources.length === 0 &&
              !searchQuery &&
              selectedCategory === "all" ? (
                <div className="p-8 text-center">
                  <div className="text-sm font-semibold text-slate-900">
                    No facts extracted yet for {product.name}
                  </div>
                  <p className="mx-auto mt-1 max-w-md text-xs text-slate-500">
                    Crawl {product.website_url} to extract verified product claims, pricing, and policies, or add a fact manually.
                  </p>
                  <div className="mt-4 flex items-center justify-center gap-2">
                    <button
                      type="button"
                      onClick={handleRereadWebsite}
                      className="ow-btn-primary"
                    >
                      <Globe className="h-3.5 w-3.5" />
                      Crawl {product.website_url}
                    </button>
                    <button
                      type="button"
                      onClick={() => setShowAddFact(true)}
                      className="ow-btn-secondary"
                    >
                      <Plus className="h-3.5 w-3.5" />
                      Add Fact Manually
                    </button>
                  </div>
                </div>
              ) : (
                <div className="p-8 text-center text-xs text-slate-500">
                  No matching facts found. Try clearing your filter or adding a new fact.
                </div>
              )
            ) : (
              facts.map((fact) => {
                const meta = FACT_CATEGORY_META[fact.category];
                const isEditing = editingId === fact.id;
                return (
                  <div
                    key={fact.id}
                    className={`flex items-start justify-between gap-4 p-4 transition-opacity ${
                      fact.enabled ? "" : "opacity-55"
                    }`}
                  >
                    <div className="min-w-0 flex-1">
                      {isEditing ? (
                        <div className="space-y-2">
                          <select
                            aria-label="Edit fact category"
                            value={editCat}
                            onChange={(e) =>
                              setEditCat(e.target.value as FactCategory)
                            }
                            className="ow-select ow-select-sm max-w-xs"
                          >
                            {ALL_FACT_CATEGORIES.map((c) => (
                              <option key={c} value={c}>
                                {FACT_CATEGORY_META[c].label}
                              </option>
                            ))}
                          </select>
                          <textarea
                            rows={2}
                            value={editClaim}
                            onChange={(e) => setEditClaim(e.target.value)}
                            className="ow-textarea"
                          />
                          <div className="flex gap-2">
                            <button
                              type="button"
                              onClick={() =>
                                void handleSaveInlineEdit(fact.id, fact.enabled)
                              }
                              className="ow-btn-primary"
                            >
                              <Check className="h-3 w-3" />
                              Save
                            </button>
                            <button
                              type="button"
                              onClick={() => setEditingId(null)}
                              className="ow-btn-secondary"
                            >
                              Cancel
                            </button>
                          </div>
                        </div>
                      ) : (
                        <>
                          <span
                            className={`inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-[11px] font-medium ring-1 ${meta.badgeClass}`}
                          >
                            <span
                              className={`h-1.5 w-1.5 rounded-full ${meta.dotClass}`}
                            />
                            {meta.label}
                          </span>
                          <p className="mt-1.5 text-sm text-slate-800">
                            {fact.claim_text}
                          </p>
                        </>
                      )}
                    </div>

                    <div className="flex shrink-0 items-center gap-2.5">
                      {!isEditing && (
                        <button
                          type="button"
                          aria-label="Edit fact"
                          onClick={() => {
                            setEditingId(fact.id);
                            setEditCat(fact.category);
                            setEditClaim(fact.claim_text);
                          }}
                          className="rounded p-1 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
                        >
                          <Edit3 className="h-3.5 w-3.5" />
                        </button>
                      )}
                      <button
                        type="button"
                        aria-label="Delete fact"
                        onClick={() => void handleDeleteFact(fact.id)}
                        className="rounded p-1 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                      <button
                        type="button"
                        role="switch"
                        aria-checked={fact.enabled}
                        aria-label={`Toggle fact ${fact.claim_text}`}
                        onClick={() => void handleToggleFact(fact)}
                        className={`relative inline-flex h-5 w-9 items-center rounded-full transition-colors ${
                          fact.enabled ? "bg-[#4a3fd6]" : "bg-slate-300"
                        }`}
                      >
                        <span
                          className={`inline-block h-3.5 w-3.5 transform rounded-full bg-white transition-transform ${
                            fact.enabled ? "translate-x-4.5" : "translate-x-1"
                          }`}
                        />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </div>
      ) : (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-3">
          {/* Add Source Form */}
          <form
            onSubmit={handleIngestSource}
            className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs"
          >
            <h2 className="text-sm font-semibold text-slate-900">
              Add Knowledge Source
            </h2>
            <div>
              <label
                htmlFor="src-type"
                className="block text-xs font-medium text-slate-700"
              >
                Source Type
              </label>
              <select
                id="src-type"
                value={sourceType}
                onChange={(e) =>
                  setSourceType(e.target.value as KnowledgeSourceType)
                }
                className="ow-select mt-1"
              >
                <option value="link">Docs / Page URL</option>
                <option value="document">Local Markdown / Text File Path</option>
                <option value="pasted_text">Pasted Internal Notes</option>
              </select>
            </div>

            <div>
              <label
                htmlFor="src-title"
                className="block text-xs font-medium text-slate-700"
              >
                Title
              </label>
              <input
                id="src-title"
                type="text"
                value={sourceTitle}
                onChange={(e) => setSourceTitle(e.target.value)}
                placeholder="e.g. API Rate Limits & SLA Spec"
                className="ow-input mt-1"
              />
            </div>

            {sourceType === "pasted_text" ? (
              <div>
                <label
                  htmlFor="src-raw"
                  className="block text-xs font-medium text-slate-700"
                >
                  Pasted Text
                </label>
                <textarea
                  id="src-raw"
                  rows={5}
                  required
                  value={sourceRawText}
                  onChange={(e) => setSourceRawText(e.target.value)}
                  placeholder="Paste pricing tables, SLA terms, founder story, or product release notes..."
                  className="ow-textarea mt-1"
                />
              </div>
            ) : (
              <div>
                <label
                  htmlFor="src-url"
                  className="block text-xs font-medium text-slate-700"
                >
                  {sourceType === "link" ? "Page URL" : "Local File Path"}
                </label>
                <input
                  id="src-url"
                  type="text"
                  required
                  value={sourceUrlOrPath}
                  onChange={(e) => setSourceUrlOrPath(e.target.value)}
                  placeholder={
                    sourceType === "link"
                      ? "https://example.com/docs/getting-started"
                      : "/path/to/spec.md"
                  }
                  className="ow-input mt-1"
                />
              </div>
            )}

            <button
              type="submit"
              className="ow-btn-primary w-full"
            >
              Ingest &amp; Extract Facts
            </button>
          </form>

          {/* Sources Table */}
          <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-2">
            <h2 className="text-sm font-semibold text-slate-900">
              Ingested Sources ({sources.length})
            </h2>
            <div className="mt-3 divide-y divide-slate-100">
              {sources.map((src) => (
                <div
                  key={src.id}
                  className="flex items-center justify-between gap-3 py-3"
                >
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <Globe className="h-3.5 w-3.5 text-slate-400" />
                      <span className="truncate text-sm font-medium text-slate-900">
                        {src.title}
                      </span>
                      <span className="rounded bg-emerald-50 px-2 py-0.5 text-[10px] font-semibold uppercase text-emerald-700">
                        {src.status}
                      </span>
                    </div>
                    <div className="mt-0.5 truncate text-xs text-slate-500">
                      {src.source_type} · {src.url_or_path || "inline note"} ·{" "}
                      {src.content_hash.slice(0, 14)}
                    </div>
                  </div>
                  <button
                    type="button"
                    aria-label={`Delete source ${src.title}`}
                    onClick={async () => {
                      setErrorMessage(null);
                      try {
                        await ipc.deleteKnowledgeSource(src.id);
                        await loadSources();
                      } catch (err) {
                        setErrorMessage(formatError(err));
                      }
                    }}
                    className="rounded p-1.5 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                  >
                    <Trash2 className="h-3.5 w-3.5" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
