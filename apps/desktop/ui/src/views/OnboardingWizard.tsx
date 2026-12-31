import React, { useEffect, useState } from "react";
import {
  AlertTriangle,
  ArrowRight,
  Check,
  CheckCircle2,
  Cpu,
  Globe,
  Loader2,
  RefreshCw,
  Search,
  Sparkles,
  Upload,
  Webhook,
  XCircle,
} from "lucide-react";
import { NavView } from "../App";
import {
  GscAuthMode,
  IntegrationKind,
  MachineModelConfig,
  MachineSettings,
  Product,
  ProviderHealth,
  formatError,
  ipc,
  parseMachineModelConfig,
} from "../lib/ipc";
import { normalizeWebsiteUrl } from "../lib/url";

interface OnboardingWizardProps {
  providers: ProviderHealth[];
  machineSettings: MachineSettings | null;
  onProvidersRefreshed: (providers: ProviderHealth[]) => void;
  onMachineSettingsChanged: (settings: MachineSettings) => void;
  onProductCreated: (product: Product) => void;
  onComplete: (navigateTo?: NavView) => void;
  onOpenDoctor: () => void;
}

type StepNum = 1 | 2 | 3 | 4;
type TaskState = "idle" | "running" | "done" | "warning";

const STEPS: { num: StepNum; label: string }[] = [
  { num: 1, label: "AI Engine" },
  { num: 2, label: "Your Website" },
  { num: 3, label: "Publishing" },
  { num: 4, label: "Search Console" },
];

export function formatProviderDetail(p: ProviderHealth): string {
  const pathPart = p.binary_path ?? "Not found in PATH";
  const parts = [pathPart];
  if (p.version) parts.push(p.version);
  if (p.error) {
    const errLower = p.error.trim().toLowerCase();
    const isDupNotFound =
      !p.binary_path && errLower.includes("not found in path");
    if (!isDupNotFound) {
      parts.push(p.error);
    }
  }
  return parts.join(" · ");
}

function makeOnboardingProduct(
  name: string,
  websiteUrl: string,
  language: string,
  country: string
): Product {
  const now = new Date().toISOString();
  return {
    id: "",
    name: name.trim(),
    website_url: websiteUrl,
    blog_path_prefixes_json: '["/blog/"]',
    language,
    country,
    description_md: "",
    brand_color: "#4a3fd6",
    design_md: "",
    design_tokens_json: "{}",
    tone_and_style: "Informative",
    style_sample_articles_json: "[]",
    global_article_instructions: "",
    global_keyword_instructions: "",
    auto_keywords_enabled: false,
    auto_publish_enabled: false,
    publish_days_json: '["Tue","Fri"]',
    publish_hour_utc: 7,
    internal_links_count: 3,
    only_prioritized_links: false,
    image_provider: "deterministic_svg",
    image_style: "sketch",
    featured_image_style: "signature",
    custom_image_preset_id: null,
    custom_featured_preset_id: null,
    toc_enabled: true,
    video_enabled: false,
    youtube_channel_url: null,
    cta_enabled: true,
    infographics_enabled: true,
    emojis_enabled: false,
    mention_similar_products: false,
    first_person_enabled: false,
    asset_store_config_json: "{}",
    created_at: now,
    updated_at: now,
  };
}

export default function OnboardingWizard({
  providers,
  machineSettings,
  onProvidersRefreshed,
  onMachineSettingsChanged,
  onProductCreated,
  onComplete,
  onOpenDoctor,
}: OnboardingWizardProps): React.ReactElement {
  const [step, setStep] = useState<StepNum>(1);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  // Step 1: AI Engine & Local Models
  const [probing, setProbing] = useState<boolean>(false);
  const [modelConfig, setModelConfig] = useState<MachineModelConfig>(() =>
    parseMachineModelConfig(machineSettings?.model_config_json)
  );
  const [showLocalModel, setShowLocalModel] = useState<boolean>(() =>
    parseMachineModelConfig(machineSettings?.model_config_json).local_model.enabled
  );
  const [detectedModels, setDetectedModels] = useState<string[]>([]);
  const [detectingLocal, setDetectingLocal] = useState<boolean>(false);
  const [savingModel, setSavingModel] = useState<boolean>(false);

  useEffect(() => {
    const parsed = parseMachineModelConfig(machineSettings?.model_config_json);
    setModelConfig(parsed);
    if (parsed.local_model.enabled) {
      setShowLocalModel(true);
    }
  }, [machineSettings?.model_config_json]);

  // Step 2: Website & Auto-Crawl
  const [prodName, setProdName] = useState<string>("");
  const [prodUrl, setProdUrl] = useState<string>("");
  const [language, setLanguage] = useState<string>("en");
  const [country, setCountry] = useState<string>("US");
  const [autoCrawl, setAutoCrawl] = useState<boolean>(true);
  const [autoDesign, setAutoDesign] = useState<boolean>(true);
  const [creatingWorkspace, setCreatingWorkspace] = useState<boolean>(false);
  const [createdProduct, setCreatedProduct] = useState<Product | null>(null);
  const [crawlState, setCrawlState] = useState<TaskState>("idle");
  const [crawlDetail, setCrawlDetail] = useState<string>("");
  const [designState, setDesignState] = useState<TaskState>("idle");
  const [designDetail, setDesignDetail] = useState<string>("");

  // Step 3: Publishing (Optional)
  const [pubKind, setPubKind] = useState<IntegrationKind>("local_markdown");
  const [pubName, setPubName] = useState<string>("Local Blog Folder");
  const [pubEndpoint, setPubEndpoint] = useState<string>("");
  const [pubSecret, setPubSecret] = useState<string>("");
  const [pubWpUser, setPubWpUser] = useState<string>("");
  const [savingPub, setSavingPub] = useState<boolean>(false);
  const [uploadingLogo, setUploadingLogo] = useState<boolean>(false);

  // Step 4: GSC (Optional)
  const [gscMode, setGscMode] = useState<GscAuthMode>("service_account");
  const [gscProperty, setGscProperty] = useState<string>("");
  const [gscEmail, setGscEmail] = useState<string>("");
  const [gscCredsJson, setGscCredsJson] = useState<string>("");
  const [connectingGsc, setConnectingGsc] = useState<boolean>(false);

  const anyCliAvailable = providers.some((p) => p.available || p.ready);
  const localModelReady =
    modelConfig.local_model.enabled &&
    Boolean(modelConfig.local_model.model.trim());

  const handleProbe = async () => {
    setErrorMessage(null);
    setProbing(true);
    try {
      const health = await ipc.getProviderHealth(true, 8000);
      onProvidersRefreshed(health);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setProbing(false);
    }
  };

  const handleDetectLocal = async () => {
    setErrorMessage(null);
    setDetectingLocal(true);
    try {
      const found = await ipc.discoverLocalModels(
        modelConfig.local_model.base_url
      );
      setDetectedModels(found);
      if (found.length > 0 && !modelConfig.local_model.model.trim()) {
        setModelConfig((prev) => ({
          ...prev,
          local_model: { ...prev.local_model, enabled: true, model: found[0] },
        }));
      }
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setDetectingLocal(false);
    }
  };

  const handleContinueFromStep1 = async () => {
    setErrorMessage(null);
    if (showLocalModel && machineSettings) {
      setSavingModel(true);
      try {
        const nextConfig: MachineModelConfig = {
          ...modelConfig,
          preferred_provider:
            modelConfig.local_model.enabled &&
            modelConfig.local_model.model.trim() &&
            modelConfig.preferred_provider === "auto"
              ? "local_model"
              : modelConfig.preferred_provider,
        };
        const updated = await ipc.updateMachineSettings({
          ...machineSettings,
          model_config_json: JSON.stringify(nextConfig),
        });
        onMachineSettingsChanged(updated);
      } catch (err) {
        setErrorMessage(formatError(err));
        setSavingModel(false);
        return;
      } finally {
        setSavingModel(false);
      }
    }
    setStep(2);
  };

  const runInitialIngestion = async (product: Product) => {
    let hadWarning = false;

    if (autoCrawl) {
      setCrawlState("running");
      setCrawlDetail(`Crawling ${product.website_url}...`);
      try {
        const summary = await ipc.rereadWebsite(product.id, false);
        setCrawlState("done");
        setCrawlDetail(
          `${summary.pages_ingested} pages ingested, +${summary.facts_added} facts extracted`
        );
      } catch (err) {
        hadWarning = true;
        setCrawlState("warning");
        setCrawlDetail(formatError(err));
      }
    } else {
      setCrawlState("idle");
      setCrawlDetail("Skipped");
    }

    if (autoDesign) {
      setDesignState("running");
      setDesignDetail("Extracting colors, surfaces, and typography...");
      try {
        const res = await ipc.syncProductDesignSystem(product.id, false);
        onProductCreated(res.product);
        setCreatedProduct(res.product);
        setDesignState("done");
        setDesignDetail(
          `${res.tokens.theme_mode} theme · ${res.tokens.primary_accent}`
        );
      } catch (err) {
        hadWarning = true;
        setDesignState("warning");
        setDesignDetail(formatError(err));
      }
    } else {
      setDesignState("idle");
      setDesignDetail("Skipped");
    }

    if (!hadWarning) {
      setStep(3);
    }
  };

  const handleCreateWebsite = async (e: React.FormEvent) => {
    e.preventDefault();
    setErrorMessage(null);

    if (!prodName.trim()) {
      setErrorMessage("Enter a product or company name.");
      return;
    }

    const normalized = normalizeWebsiteUrl(prodUrl);
    if (!normalized.ok) {
      setErrorMessage(normalized.error);
      return;
    }

    setCreatingWorkspace(true);
    try {
      const saved = await ipc.upsertProduct(
        makeOnboardingProduct(prodName, normalized.url, language, country)
      );
      setCreatedProduct(saved);
      onProductCreated(saved);

      try {
        const host = new URL(saved.website_url).hostname.replace(/^www\./, "");
        setGscProperty(`sc-domain:${host}`);
      } catch {
        setGscProperty(saved.website_url);
      }

      if (autoCrawl || autoDesign) {
        await runInitialIngestion(saved);
      } else {
        setStep(3);
      }
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setCreatingWorkspace(false);
    }
  };

  const handleSavePublisher = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!createdProduct) return;
    if (!pubName.trim() || !pubEndpoint.trim()) {
      setErrorMessage("Enter both an integration name and destination.");
      return;
    }
    setErrorMessage(null);
    setSavingPub(true);

    const configJson =
      pubKind === "local_markdown"
        ? JSON.stringify({
            output_dir: pubEndpoint.trim(),
            write_html: false,
            images_subdir: "images",
          })
        : pubKind === "sanity"
          ? JSON.stringify({
              project_id: pubEndpoint.trim(),
              dataset: "production",
              api_version: "2024-01-01",
              document_type: "post",
              publish_immediately: true,
              site_blog_url_prefix: null,
              body_field: "body",
              body_format: "portable_text",
              image_block_type: "image",
            })
          : pubKind === "payload"
            ? JSON.stringify({
                site_url: pubEndpoint.trim(),
                collection_slug: "posts",
                media_collection_slug: "media",
                auth_scheme: "api_key",
                auth_collection: "users",
                post_status: "published",
              })
            : pubKind === "wordpress"
              ? JSON.stringify({
                  site_url: pubEndpoint.trim(),
                  username: pubWpUser.trim(),
                  post_status: "publish",
                })
              : JSON.stringify({ endpoint_url: pubEndpoint.trim() });

    try {
      await ipc.upsertIntegration(
        {
          id: "",
          product_id: createdProduct.id,
          name: pubName.trim(),
          kind: pubKind,
          config_json: configJson,
          secret_ref: "",
          handles_updates: true,
          is_default: true,
          created_at: "",
          updated_at: "",
        },
        pubSecret.trim() || null
      );
      setStep(4);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSavingPub(false);
    }
  };

  const handleConnectGsc = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!createdProduct) return;
    if (!gscProperty.trim()) {
      setErrorMessage("Enter your Google Search Console property.");
      return;
    }
    setErrorMessage(null);
    setConnectingGsc(true);
    try {
      await ipc.upsertGscConnection(
        {
          id: "",
          product_id: createdProduct.id,
          property_url: gscProperty.trim(),
          auth_mode: gscMode,
          account_email: gscEmail.trim() || null,
          secret_ref: "",
          last_synced_at: null,
          last_error: null,
          created_at: "",
          updated_at: "",
        },
        gscCredsJson.trim() || null
      );
      await ipc.syncGsc(createdProduct.id);
      onComplete("home");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setConnectingGsc(false);
    }
  };

  return (
    <div className="mx-auto max-w-3xl px-6 py-10">
      <div className="mb-6 flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Set Up OutWriter
          </h1>
          <p className="mt-1 text-xs text-slate-500">
            Connect your local AI engine, crawl your website, and optionally wire publishing and Search Console.
          </p>
        </div>
        <button
          type="button"
          onClick={onOpenDoctor}
          className="text-xs font-medium text-[#4a3fd6] hover:underline"
        >
          Open Provider Doctor
        </button>
      </div>

      {/* 4-Step Progress Bar */}
      <ol className="mb-6 grid grid-cols-4 gap-2">
        {STEPS.map((s) => {
          const isCurrent = step === s.num;
          const isDone = step > s.num;
          return (
            <li
              key={s.num}
              className={`flex items-center gap-2 rounded-xl border px-3 py-2 text-xs font-medium ${
                isCurrent
                  ? "border-[#4a3fd6] bg-[#4a3fd6]/5 text-[#4a3fd6]"
                  : isDone
                    ? "border-emerald-200 bg-emerald-50/70 text-emerald-800"
                    : "border-slate-200 bg-white text-slate-500"
              }`}
            >
              <span
                className={`flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[11px] font-semibold ${
                  isCurrent
                    ? "bg-[#4a3fd6] text-white"
                    : isDone
                      ? "bg-emerald-600 text-white"
                      : "bg-slate-100 text-slate-600"
                }`}
              >
                {isDone ? <Check className="h-3 w-3" /> : s.num}
              </span>
              <span className="truncate">{s.label}</span>
            </li>
          );
        })}
      </ol>

      {errorMessage && (
        <div
          role="alert"
          className="mb-4 flex items-center justify-between gap-2 rounded-lg border border-rose-200 bg-rose-50 px-4 py-2.5 text-xs font-medium text-rose-900"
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

      {/* Step 1: AI Engine & Local Models */}
      {step === 1 && (
        <div className="space-y-5 rounded-2xl border border-slate-200 bg-white p-6 shadow-xs">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="flex items-center gap-2 text-base font-semibold text-slate-900">
                <Cpu className="h-4 w-4 text-[#4a3fd6]" />
                1. Verify Your Local AI Engine
              </h2>
              <p className="mt-0.5 text-xs text-slate-500">
                OutWriter runs on your existing Claude, Codex, or Gemini CLI subscription, or a local model server.
              </p>
            </div>
            <button
              type="button"
              disabled={probing}
              onClick={() => void handleProbe()}
              className="ow-btn-secondary"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${probing ? "animate-spin" : ""}`}
              />
              {probing ? "Probing..." : "Probe Readiness"}
            </button>
          </div>

          <div className="divide-y divide-slate-100 rounded-xl border border-slate-200 px-4">
            {providers.map((p) => (
              <div
                key={p.provider}
                className="flex items-center justify-between gap-3 py-3 text-xs"
              >
                <div>
                  <div className="flex items-center gap-2 font-semibold uppercase text-slate-900">
                    <span>{p.provider} CLI</span>
                    {p.ready ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-emerald-50 px-2 py-0.5 text-[10px] font-semibold text-emerald-700">
                        <CheckCircle2 className="h-3 w-3" />
                        Ready
                      </span>
                    ) : p.available && p.error ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-semibold text-rose-700">
                        <AlertTriangle className="h-3 w-3" />
                        Needs Auth
                      </span>
                    ) : p.available ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-amber-50 px-2 py-0.5 text-[10px] font-semibold text-amber-800">
                        <AlertTriangle className="h-3 w-3" />
                        Installed (Unverified)
                      </span>
                    ) : (
                      <span className="inline-flex items-center gap-1 rounded-full bg-slate-100 px-2 py-0.5 text-[10px] font-semibold text-slate-600">
                        <XCircle className="h-3 w-3" />
                        Missing
                      </span>
                    )}
                  </div>
                  <div className="mt-0.5 font-mono text-[11px] text-slate-500">
                    {formatProviderDetail(p)}
                  </div>
                </div>
              </div>
            ))}
          </div>

          {/* Inline Local Model Toggle */}
          <div className="rounded-xl border border-slate-200 bg-slate-50/70 p-4">
            <label className="flex cursor-pointer items-center justify-between gap-3 text-xs font-semibold text-slate-900">
              <span>Use a local open-weight model (Ollama, LM Studio, llama.cpp)</span>
              <input
                type="checkbox"
                checked={showLocalModel}
                onChange={(e) => {
                  const checked = e.target.checked;
                  setShowLocalModel(checked);
                  setModelConfig((prev) => ({
                    ...prev,
                    local_model: { ...prev.local_model, enabled: checked },
                  }));
                }}
                className="rounded border-slate-300 text-[#4a3fd6]"
              />
            </label>

            {showLocalModel && (
              <div className="mt-3 space-y-3 border-t border-slate-200 pt-3">
                <div className="flex flex-wrap gap-2">
                  <button
                    type="button"
                    onClick={() =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          enabled: true,
                          base_url: "http://127.0.0.1:11434/v1",
                        },
                      }))
                    }
                    className="rounded border border-slate-200 bg-white px-2.5 py-1 text-[11px] font-medium text-slate-700 hover:bg-slate-100"
                  >
                    Ollama (11434)
                  </button>
                  <button
                    type="button"
                    onClick={() =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          enabled: true,
                          base_url: "http://127.0.0.1:1234/v1",
                        },
                      }))
                    }
                    className="rounded border border-slate-200 bg-white px-2.5 py-1 text-[11px] font-medium text-slate-700 hover:bg-slate-100"
                  >
                    LM Studio (1234)
                  </button>
                </div>
                <div className="flex gap-2">
                  <input
                    type="url"
                    aria-label="Local Model Server Base URL"
                    value={modelConfig.local_model.base_url}
                    onChange={(e) =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          base_url: e.target.value,
                        },
                      }))
                    }
                    placeholder="http://127.0.0.1:11434/v1"
                    className="ow-input flex-1 font-mono text-xs"
                  />
                  <button
                    type="button"
                    disabled={detectingLocal}
                    onClick={() => void handleDetectLocal()}
                    className="ow-btn-secondary"
                  >
                    {detectingLocal ? "Detecting..." : "Detect Models"}
                  </button>
                </div>
                {detectedModels.length > 0 ? (
                  <select
                    aria-label="Select Detected Local Model"
                    value={modelConfig.local_model.model}
                    onChange={(e) =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          enabled: true,
                          model: e.target.value,
                        },
                      }))
                    }
                    className="ow-select font-mono text-xs"
                  >
                    <option value="">Select a detected model...</option>
                    {detectedModels.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    type="text"
                    aria-label="Local Model ID"
                    value={modelConfig.local_model.model}
                    onChange={(e) =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          enabled: true,
                          model: e.target.value,
                        },
                      }))
                    }
                    placeholder="e.g. qwen2.5:32b or llama3.3:70b"
                    className="ow-input font-mono text-xs"
                  />
                )}
              </div>
            )}
          </div>

          <div className="rounded-lg border border-amber-200 bg-amber-50/70 px-3.5 py-2.5 text-[11px] leading-relaxed text-amber-950">
            <strong>Image generation note:</strong> Built-in{" "}
            <code className="font-mono">DESIGN.md</code> vector SVG covers and
            diagrams work with every model (including Claude and local models).
            Raster AI artwork requires ChatGPT / OpenAI (
            <code className="font-mono">gpt-image-1</code>) or Google
            Antigravity / Gemini.
          </div>

          {!anyCliAvailable && !localModelReady && (
            <div className="rounded-lg border border-slate-200 bg-slate-50 px-3.5 py-2.5 text-xs text-slate-600">
              No AI CLI or local model is active yet. You can still create your workspace and crawl your site first, then sign in later.
            </div>
          )}

          <div className="flex justify-end pt-1">
            <button
              type="button"
              disabled={savingModel}
              onClick={() => void handleContinueFromStep1()}
              className="ow-btn-primary px-4"
            >
              {savingModel ? "Saving..." : "Continue to Website Setup"}
              <ArrowRight className="h-3.5 w-3.5" />
            </button>
          </div>
        </div>
      )}

      {/* Step 2: Add Website + Auto-Crawl + DESIGN.md */}
      {step === 2 && (
        <form
          onSubmit={handleCreateWebsite}
          className="space-y-4 rounded-2xl border border-slate-200 bg-white p-6 shadow-xs"
        >
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold text-slate-900">
              <Globe className="h-4 w-4 text-[#4a3fd6]" />
              2. Add Your Product Website
            </h2>
            <p className="mt-0.5 text-xs text-slate-500">
              OutWriter creates a workspace in your local SQLite database and can immediately crawl your site and extract its design system.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div>
              <label
                htmlFor="onboard-prod-name"
                className="block text-xs font-medium text-slate-700"
              >
                Product Name
              </label>
              <input
                id="onboard-prod-name"
                type="text"
                autoFocus
                required
                value={prodName}
                onChange={(e) => setProdName(e.target.value)}
                placeholder="e.g. Acme API"
                className="ow-input mt-1"
              />
            </div>

            <div>
              <label
                htmlFor="onboard-prod-url"
                className="block text-xs font-medium text-slate-700"
              >
                Website URL
              </label>
              <input
                id="onboard-prod-url"
                type="text"
                inputMode="url"
                required
                value={prodUrl}
                onChange={(e) => setProdUrl(e.target.value)}
                placeholder="https://example.com"
                className="ow-input mt-1"
              />
            </div>

            <div>
              <label
                htmlFor="onboard-language"
                className="block text-xs font-medium text-slate-700"
              >
                Language
              </label>
              <select
                id="onboard-language"
                value={language}
                onChange={(e) => setLanguage(e.target.value)}
                className="ow-select mt-1"
              >
                <option value="en">English (en)</option>
                <option value="es">Spanish (es)</option>
                <option value="fr">French (fr)</option>
                <option value="de">German (de)</option>
                <option value="pt">Portuguese (pt)</option>
                <option value="ja">Japanese (ja)</option>
              </select>
            </div>

            <div>
              <label
                htmlFor="onboard-country"
                className="block text-xs font-medium text-slate-700"
              >
                Target Country
              </label>
              <select
                id="onboard-country"
                value={country}
                onChange={(e) => setCountry(e.target.value)}
                className="ow-select mt-1"
              >
                <option value="US">United States (US)</option>
                <option value="GB">United Kingdom (GB)</option>
                <option value="CA">Canada (CA)</option>
                <option value="AU">Australia (AU)</option>
                <option value="DE">Germany (DE)</option>
                <option value="IN">India (IN)</option>
              </select>
            </div>
          </div>

          <div className="space-y-2 rounded-xl border border-slate-200 bg-slate-50/70 p-3.5 text-xs">
            <label className="flex items-center gap-2 font-medium text-slate-800">
              <input
                type="checkbox"
                checked={autoCrawl}
                onChange={(e) => setAutoCrawl(e.target.checked)}
                className="rounded border-slate-300 text-[#4a3fd6]"
              />
              Crawl website into Business Knowledge right away
            </label>
            <label className="flex items-center gap-2 font-medium text-slate-800">
              <input
                type="checkbox"
                checked={autoDesign}
                onChange={(e) => setAutoDesign(e.target.checked)}
                className="rounded border-slate-300 text-[#4a3fd6]"
              />
              Extract <code className="font-mono">DESIGN.md</code> brand colors
              and typography
            </label>
          </div>

          {(crawlState !== "idle" || designState !== "idle") && (
            <div className="space-y-2 rounded-xl border border-slate-200 bg-white p-3.5 text-xs">
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium text-slate-800">
                  Website Knowledge Crawl
                </span>
                <span className="flex items-center gap-1.5 text-slate-600">
                  {crawlState === "running" && (
                    <Loader2 className="h-3.5 w-3.5 animate-spin text-[#4a3fd6]" />
                  )}
                  {crawlState === "done" && (
                    <CheckCircle2 className="h-3.5 w-3.5 text-emerald-600" />
                  )}
                  {crawlState === "warning" && (
                    <AlertTriangle className="h-3.5 w-3.5 text-amber-600" />
                  )}
                  {crawlDetail}
                </span>
              </div>
              <div className="flex items-center justify-between gap-2">
                <span className="font-medium text-slate-800">
                  <code className="font-mono">DESIGN.md</code> Extraction
                </span>
                <span className="flex items-center gap-1.5 text-slate-600">
                  {designState === "running" && (
                    <Loader2 className="h-3.5 w-3.5 animate-spin text-[#4a3fd6]" />
                  )}
                  {designState === "done" && (
                    <CheckCircle2 className="h-3.5 w-3.5 text-emerald-600" />
                  )}
                  {designState === "warning" && (
                    <AlertTriangle className="h-3.5 w-3.5 text-amber-600" />
                  )}
                  {designDetail}
                </span>
              </div>
            </div>
          )}

          <div className="flex flex-wrap items-center justify-between gap-2 pt-2">
            <button
              type="button"
              onClick={() => setStep(1)}
              className="ow-btn-secondary"
            >
              Back
            </button>
            <div className="flex items-center gap-2">
              {createdProduct && (
                <button
                  type="button"
                  onClick={() => setStep(3)}
                  className="ow-btn-secondary"
                >
                  Continue to Publishing
                  <ArrowRight className="h-3.5 w-3.5" />
                </button>
              )}
              <button
                type="submit"
                disabled={creatingWorkspace}
                className="ow-btn-primary px-4"
              >
                {creatingWorkspace ? (
                  <>
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                    Setting up workspace...
                  </>
                ) : createdProduct ? (
                  "Retry Crawl & Design Sync"
                ) : (
                  <>
                    Create &amp; Crawl Workspace
                    <ArrowRight className="h-3.5 w-3.5" />
                  </>
                )}
              </button>
            </div>
          </div>
        </form>
      )}

      {/* Step 3: Publishing Target (Optional) */}
      {step === 3 && (
        <form
          onSubmit={handleSavePublisher}
          className="space-y-4 rounded-2xl border border-slate-200 bg-white p-6 shadow-xs"
        >
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold text-slate-900">
              <Webhook className="h-4 w-4 text-[#4a3fd6]" />
              3. Connect a Publishing Target (Optional)
            </h2>
            <p className="mt-0.5 text-xs text-slate-500">
              Choose where finished articles and WebP visuals should publish, or skip and configure this later.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div>
              <label
                htmlFor="onboard-pub-kind"
                className="block text-xs font-medium text-slate-700"
              >
                Publisher Kind
              </label>
              <select
                id="onboard-pub-kind"
                value={pubKind}
                onChange={(e) => {
                  const next = e.target.value as IntegrationKind;
                  setPubKind(next);
                  setPubName(
                    next === "local_markdown"
                      ? "Local Blog Folder"
                      : next === "payload"
                        ? "Payload CMS"
                        : next === "sanity"
                          ? "Sanity CMS"
                          : next === "wordpress"
                            ? "WordPress Blog"
                            : "Custom Webhook"
                  );
                }}
                className="ow-select mt-1"
              >
                <option value="local_markdown">Local Markdown + Assets</option>
                <option value="payload">Payload CMS (REST + Media)</option>
                <option value="sanity">Sanity CMS (API + CDN)</option>
                <option value="wordpress">WordPress REST API</option>
                <option value="webhook">Custom Bearer Webhook</option>
              </select>
            </div>

            <div>
              <label
                htmlFor="onboard-pub-name"
                className="block text-xs font-medium text-slate-700"
              >
                Integration Name
              </label>
              <input
                id="onboard-pub-name"
                type="text"
                value={pubName}
                onChange={(e) => setPubName(e.target.value)}
                placeholder="e.g. Production Blog"
                className="ow-input mt-1"
              />
            </div>
          </div>

          <div>
            <label
              htmlFor="onboard-pub-endpoint"
              className="block text-xs font-medium text-slate-700"
            >
              {pubKind === "local_markdown"
                ? "Output Folder Path"
                : pubKind === "sanity"
                  ? "Sanity Project ID"
                  : pubKind === "payload"
                    ? "Payload CMS Base URL"
                    : pubKind === "wordpress"
                      ? "WordPress Site URL"
                      : "Webhook Endpoint URL"}
            </label>
            <input
              id="onboard-pub-endpoint"
              type="text"
              value={pubEndpoint}
              onChange={(e) => setPubEndpoint(e.target.value)}
              placeholder={
                pubKind === "local_markdown"
                  ? "/path/to/content/blog"
                  : pubKind === "sanity"
                    ? "abc123xyz"
                    : "https://cms.example.com"
              }
              className="ow-input mt-1"
            />
          </div>

          {pubKind === "wordpress" && (
            <div>
              <label
                htmlFor="onboard-wp-user"
                className="block text-xs font-medium text-slate-700"
              >
                WordPress Username
              </label>
              <input
                id="onboard-wp-user"
                type="text"
                value={pubWpUser}
                onChange={(e) => setPubWpUser(e.target.value)}
                placeholder="editor"
                className="ow-input mt-1"
              />
            </div>
          )}

          {pubKind !== "local_markdown" && (
            <div>
              <label
                htmlFor="onboard-pub-secret"
                className="block text-xs font-medium text-slate-700"
              >
                API Token / Password (Stored Encrypted Locally)
              </label>
              <input
                id="onboard-pub-secret"
                type="password"
                value={pubSecret}
                onChange={(e) => setPubSecret(e.target.value)}
                placeholder="Paste token"
                className="ow-input mt-1"
              />
            </div>
          )}

          {createdProduct && (
            <div className="rounded-lg border border-slate-200 bg-slate-50/70 p-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <div className="text-xs font-medium text-slate-800">
                    Brand Logo for Covers (Optional)
                  </div>
                  <div className="text-[11px] text-slate-500">
                    Upload your SVG, PNG, or WebP logo to stamp onto generated covers.
                  </div>
                </div>
                <label className="ow-btn-secondary cursor-pointer py-1 text-[11px]">
                  <Upload className="h-3 w-3" />
                  {uploadingLogo
                    ? "Uploading..."
                    : createdProduct.logo_light_path
                      ? "Logo Uploaded"
                      : "Upload Logo"}
                  <input
                    type="file"
                    accept=".svg,.png,.webp,image/svg+xml,image/png,image/webp"
                    aria-label="Brand Logo for Covers"
                    disabled={uploadingLogo}
                    onChange={(e) => {
                      const file = e.target.files?.[0];
                      if (!file || !createdProduct) return;
                      setUploadingLogo(true);
                      setErrorMessage(null);
                      const reader = new FileReader();
                      reader.onload = async () => {
                        try {
                          const dataUrl =
                            typeof reader.result === "string"
                              ? reader.result
                              : "";
                          const updated = await ipc.uploadProductLogo(
                            createdProduct.id,
                            "light",
                            file.name,
                            dataUrl
                          );
                          setCreatedProduct(updated);
                          onProductCreated(updated);
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        } finally {
                          setUploadingLogo(false);
                        }
                      };
                      reader.onerror = () => {
                        setUploadingLogo(false);
                        setErrorMessage("Failed to read logo file.");
                      };
                      reader.readAsDataURL(file);
                      e.target.value = "";
                    }}
                    className="sr-only"
                  />
                </label>
              </div>
            </div>
          )}

          <div className="flex items-center justify-between pt-2">
            <button
              type="button"
              onClick={() => setStep(4)}
              className="ow-btn-secondary"
            >
              Skip for now
            </button>
            <button
              type="submit"
              disabled={savingPub}
              className="ow-btn-primary px-4"
            >
              {savingPub ? "Saving..." : "Save & Continue"}
              <ArrowRight className="h-3.5 w-3.5" />
            </button>
          </div>
        </form>
      )}

      {/* Step 4: Google Search Console (Optional) */}
      {step === 4 && (
        <form
          onSubmit={handleConnectGsc}
          className="space-y-4 rounded-2xl border border-slate-200 bg-white p-6 shadow-xs"
        >
          <div>
            <h2 className="flex items-center gap-2 text-base font-semibold text-slate-900">
              <Search className="h-4 w-4 text-[#4a3fd6]" />
              4. Connect Google Search Console (Optional)
            </h2>
            <p className="mt-0.5 text-xs text-slate-500">
              Ground keyword research and content refreshes in your real 28-day search queries and rankings.
            </p>
          </div>

          <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div>
              <label
                htmlFor="onboard-gsc-prop"
                className="block text-xs font-medium text-slate-700"
              >
                GSC Property
              </label>
              <input
                id="onboard-gsc-prop"
                type="text"
                value={gscProperty}
                onChange={(e) => setGscProperty(e.target.value)}
                placeholder="sc-domain:example.com"
                className="ow-input mt-1"
              />
            </div>

            <div>
              <label
                htmlFor="onboard-gsc-mode"
                className="block text-xs font-medium text-slate-700"
              >
                Auth Mode
              </label>
              <select
                id="onboard-gsc-mode"
                value={gscMode}
                onChange={(e) => setGscMode(e.target.value as GscAuthMode)}
                className="ow-select mt-1"
              >
                <option value="service_account">
                  Google Service Account JSON (Direct)
                </option>
                <option value="oauth">Direct Google OAuth 2.0</option>
                <option value="composio">Composio CLI (Optional)</option>
              </select>
            </div>
          </div>

          <div>
            <label
              htmlFor="onboard-gsc-email"
              className="block text-xs font-medium text-slate-700"
            >
              Service Account / Google Account Email (Optional)
            </label>
            <input
              id="onboard-gsc-email"
              type="text"
              value={gscEmail}
              onChange={(e) => setGscEmail(e.target.value)}
              placeholder="gsc-reader@project.iam.gserviceaccount.com"
              className="ow-input mt-1"
            />
          </div>

          {gscMode !== "composio" && (
            <div>
              <label
                htmlFor="onboard-gsc-json"
                className="block text-xs font-medium text-slate-700"
              >
                Credentials JSON (Stored Encrypted Locally)
              </label>
              <textarea
                id="onboard-gsc-json"
                rows={3}
                value={gscCredsJson}
                onChange={(e) => setGscCredsJson(e.target.value)}
                placeholder='{"type":"service_account","client_email":"...","private_key":"..."}'
                className="ow-textarea mt-1 font-mono text-xs"
              />
            </div>
          )}

          {createdProduct && (
            <div className="rounded-lg border border-slate-200 bg-slate-50/70 p-3 space-y-2">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <div className="text-xs font-medium text-slate-800">
                    Brand Logo for Covers (Optional)
                  </div>
                  <div className="text-[11px] text-slate-500">
                    Upload your SVG, PNG, or WebP logo to stamp onto generated covers.
                  </div>
                </div>
                <label className="ow-btn-secondary cursor-pointer py-1 text-[11px]">
                  <Upload className="h-3 w-3" />
                  {uploadingLogo
                    ? "Uploading..."
                    : createdProduct.logo_light_path
                      ? "Logo Uploaded"
                      : "Upload Logo"}
                  <input
                    type="file"
                    accept=".svg,.png,.webp,image/svg+xml,image/png,image/webp"
                    aria-label="Brand Logo for Covers"
                    disabled={uploadingLogo}
                    onChange={(e) => {
                      const file = e.target.files?.[0];
                      if (!file || !createdProduct) return;
                      setUploadingLogo(true);
                      setErrorMessage(null);
                      const reader = new FileReader();
                      reader.onload = async () => {
                        try {
                          const dataUrl =
                            typeof reader.result === "string"
                              ? reader.result
                              : "";
                          const updated = await ipc.uploadProductLogo(
                            createdProduct.id,
                            "light",
                            file.name,
                            dataUrl
                          );
                          setCreatedProduct(updated);
                          onProductCreated(updated);
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        } finally {
                          setUploadingLogo(false);
                        }
                      };
                      reader.onerror = () => {
                        setUploadingLogo(false);
                        setErrorMessage("Failed to read logo file.");
                      };
                      reader.readAsDataURL(file);
                      e.target.value = "";
                    }}
                    className="sr-only"
                  />
                </label>
              </div>
            </div>
          )}

          <div className="flex items-center justify-between pt-2">
            <button
              type="button"
              onClick={() => onComplete("home")}
              className="ow-btn-secondary"
            >
              Skip &amp; Open Dashboard
            </button>
            <button
              type="submit"
              disabled={connectingGsc}
              className="ow-btn-primary px-4"
            >
              <Sparkles className="h-3.5 w-3.5" />
              {connectingGsc ? "Connecting..." : "Connect & Open Dashboard"}
            </button>
          </div>
        </form>
      )}
    </div>
  );
}
