import React, { useCallback, useEffect, useState } from "react";
import {
  AlertTriangle,
  CheckCircle2,
  Download,
  Plus,
  RefreshCw,
  Send,
  Terminal,
  Trash2,
  Webhook,
  XCircle,
} from "lucide-react";
import {
  AppUpdateInfo,
  InstallCliOutcome,
  Integration,
  IntegrationKind,
  MachineModelConfig,
  MachineSettings,
  Product,
  ProviderHealth,
  VaultMode,
  formatError,
  ipc,
  parseMachineModelConfig,
} from "../lib/ipc";
import { formatProviderDetail } from "./OnboardingWizard";

interface IntegrationsDoctorViewProps {
  product: Product | null;
  machineSettings: MachineSettings | null;
  providers: ProviderHealth[];
  onMachineSettingsChanged: (settings: MachineSettings) => void;
  onProvidersRefreshed: (providers: ProviderHealth[]) => void;
}

const KIND_LABELS: Record<IntegrationKind, string> = {
  outrank_webhook: "Outrank Bearer Webhook",
  sanity: "Sanity CMS (Direct API + CDN Assets)",
  payload: "Payload CMS (Direct REST + Media)",
  local_markdown: "Local Markdown + Assets",
  wordpress: "WordPress REST API",
};

export default function IntegrationsDoctorView({
  product,
  machineSettings,
  providers,
  onMachineSettingsChanged,
  onProvidersRefreshed,
}: IntegrationsDoctorViewProps): React.ReactElement {
  const [integrations, setIntegrations] = useState<Integration[]>([]);
  const [kind, setKind] = useState<IntegrationKind>("outrank_webhook");
  const [name, setName] = useState<string>("");
  const [endpointOrDir, setEndpointOrDir] = useState<string>("");
  const [wpUsername, setWpUsername] = useState<string>("");
  const [sanityDataset, setSanityDataset] = useState<string>("production");
  const [sanityDocType, setSanityDocType] = useState<string>("post");
  const [sanityBodyField, setSanityBodyField] = useState<string>("body");
  const [sanityBodyFormat, setSanityBodyFormat] = useState<
    "portable_text" | "markdown" | "html"
  >("portable_text");
  const [sanityImageBlockType, setSanityImageBlockType] =
    useState<string>("image");
  const [sanityCodeBlockType, setSanityCodeBlockType] = useState<string>("");
  const [sanityTableBlockType, setSanityTableBlockType] = useState<string>("");
  const [sanityBlogPrefix, setSanityBlogPrefix] = useState<string>("");
  const [payloadCollection, setPayloadCollection] = useState<string>("posts");
  const [payloadMediaCollection, setPayloadMediaCollection] =
    useState<string>("media");
  const [payloadAuthScheme, setPayloadAuthScheme] =
    useState<string>("api_key");
  const [secretToken, setSecretToken] = useState<string>("");
  const [isDefault, setIsDefault] = useState<boolean>(true);
  const [handlesUpdates, setHandlesUpdates] = useState<boolean>(true);

  const [cliInstall, setCliInstall] = useState<InstallCliOutcome | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [probing, setProbing] = useState<boolean>(false);

  const [modelConfig, setModelConfig] = useState<MachineModelConfig>(() =>
    parseMachineModelConfig(machineSettings?.model_config_json)
  );
  const [detectedLocalModels, setDetectedLocalModels] = useState<string[]>([]);
  const [detectingLocal, setDetectingLocal] = useState<boolean>(false);
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [installingUpdate, setInstallingUpdate] = useState<boolean>(false);
  const [updateInfo, setUpdateInfo] = useState<AppUpdateInfo | null>(null);

  useEffect(() => {
    setModelConfig(parseMachineModelConfig(machineSettings?.model_config_json));
  }, [machineSettings?.model_config_json]);

  const loadIntegrations = useCallback(async () => {
    if (!product) {
      setIntegrations([]);
      return;
    }
    try {
      const list = await ipc.listIntegrations(product.id);
      setIntegrations(list);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product]);

  useEffect(() => {
    setErrorMessage(null);
    void loadIntegrations();
  }, [loadIntegrations]);

  const handleAddIntegration = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!product || !name.trim() || !endpointOrDir.trim()) return;
    setErrorMessage(null);
    const configJson =
      kind === "outrank_webhook"
        ? JSON.stringify({ endpoint_url: endpointOrDir.trim() })
        : kind === "local_markdown"
          ? JSON.stringify({
              output_dir: endpointOrDir.trim(),
              write_html: false,
              images_subdir: "images",
            })
          : kind === "sanity"
            ? JSON.stringify({
                project_id: endpointOrDir.trim(),
                dataset: sanityDataset.trim() || "production",
                api_version: "2024-01-01",
                document_type: sanityDocType.trim() || "post",
                publish_immediately: true,
                site_blog_url_prefix: sanityBlogPrefix.trim() || null,
                body_field: sanityBodyField.trim() || "body",
                body_format: sanityBodyFormat,
                image_block_type: sanityImageBlockType.trim() || "image",
                code_block_type: sanityCodeBlockType.trim() || null,
                table_block_type: sanityTableBlockType.trim() || null,
              })
            : kind === "payload"
              ? JSON.stringify({
                  site_url: endpointOrDir.trim(),
                  collection_slug: payloadCollection.trim() || "posts",
                  media_collection_slug:
                    payloadMediaCollection.trim() || "media",
                  auth_scheme: payloadAuthScheme,
                  auth_collection: "users",
                  post_status: "published",
                })
              : JSON.stringify({
                  site_url: endpointOrDir.trim(),
                  username: wpUsername.trim(),
                  post_status: "publish",
                });

    try {
      await ipc.upsertIntegration(
        {
          id: "",
          product_id: product.id,
          name: name.trim(),
          kind,
          config_json: configJson,
          secret_ref: null,
          handles_updates: handlesUpdates,
          is_default: isDefault,
          created_at: "",
          updated_at: "",
        },
        secretToken.trim() || null
      );
      setName("");
      setEndpointOrDir("");
      setSecretToken("");
      await loadIntegrations();
      setToast(`Added ${KIND_LABELS[kind]} integration.`);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleTestDelivery = async (integrationId: string) => {
    setErrorMessage(null);
    try {
      const receipt = await ipc.testIntegrationWebhook(integrationId);
      setToast(receipt.message);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleReprobeProviders = async () => {
    setErrorMessage(null);
    setProbing(true);
    try {
      const health = await ipc.getProviderHealth(true, 8000);
      onProvidersRefreshed(health);
      setToast("Completed live CLI Provider Doctor probe.");
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setProbing(false);
    }
  };

  const handleUpdateMachine = async (patch: Partial<MachineSettings>) => {
    if (!machineSettings) return;
    setErrorMessage(null);
    try {
      const updated = await ipc.updateMachineSettings({
        ...machineSettings,
        ...patch,
      });
      onMachineSettingsChanged(updated);
      setToast("Updated machine-local scheduler & CLI runner settings.");
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleInstallCli = async () => {
    setErrorMessage(null);
    try {
      const outcome = await ipc.installCliToPath();
      setCliInstall(outcome);
      setToast(`Installed outwriter CLI to ${outcome.installed_path}`);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleDetectLocalModels = async () => {
    setErrorMessage(null);
    setDetectingLocal(true);
    try {
      const found = await ipc.discoverLocalModels(
        modelConfig.local_model.base_url
      );
      setDetectedLocalModels(found);
      if (found.length > 0 && !modelConfig.local_model.model.trim()) {
        setModelConfig((prev) => ({
          ...prev,
          local_model: { ...prev.local_model, model: found[0] ?? "" },
        }));
      }
      setToast(
        found.length > 0
          ? `Detected ${found.length} local model(s) from ${modelConfig.local_model.base_url}.`
          : `Reachable at ${modelConfig.local_model.base_url}, but no models were listed.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setDetectingLocal(false);
    }
  };

  const handleSaveModelRouting = async () => {
    if (!machineSettings) return;
    setErrorMessage(null);
    try {
      const cleanedModels: Record<string, string> = {};
      for (const [k, v] of Object.entries(modelConfig.cli_models)) {
        if (v.trim()) cleanedModels[k] = v.trim();
      }
      const nextPayload: MachineModelConfig = {
        preferred_provider: modelConfig.preferred_provider || "auto",
        cli_models: cleanedModels,
        local_model: {
          enabled: modelConfig.local_model.enabled,
          base_url:
            modelConfig.local_model.base_url.trim() ||
            "http://127.0.0.1:11434/v1",
          model: modelConfig.local_model.model.trim(),
        },
      };
      const updated = await ipc.updateMachineSettings({
        ...machineSettings,
        model_config_json: JSON.stringify(nextPayload),
      });
      onMachineSettingsChanged(updated);
      setToast("Saved AI model & local model routing settings.");
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  return (
    <div className="mx-auto max-w-6xl space-y-6 p-6">
      <div>
        <h1 className="text-xl font-bold tracking-tight text-slate-900">
          CMS Integrations &amp; Provider Doctor
        </h1>
        <p className="text-xs text-slate-500">
          Configure Sanity CMS, Payload CMS, Outrank Bearer Webhooks, WordPress REST, Local Markdown, local signed-in AI CLIs, and the{" "}
          <code className="font-mono">outwriter</code> sidecar CLI.
        </p>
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
        <div className="flex items-center gap-2 rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2.5 text-xs font-medium text-emerald-900">
          <CheckCircle2 className="h-4 w-4 text-emerald-600" />
          {toast}
        </div>
      )}

      {/* Section 1: Local Subscription CLI Provider Doctor & Background Scheduler */}
      <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-12">
        <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-7">
          <div className="flex items-center justify-between">
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                CLI Provider Doctor
              </h2>
              <p className="text-xs text-slate-500">
                Automatic role routing &amp; fallback across local signed-in AI CLIs
              </p>
            </div>
            <button
              type="button"
              disabled={probing}
              onClick={() => void handleReprobeProviders()}
              className="ow-btn-secondary"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${probing ? "animate-spin" : ""}`}
              />
              Probe Readiness
            </button>
          </div>

          <div className="mt-4 divide-y divide-slate-100">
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
                        Needs Auth / Error
                      </span>
                    ) : p.available ? (
                      <span className="inline-flex items-center gap-1 rounded-full bg-amber-50 px-2 py-0.5 text-[10px] font-semibold text-amber-800">
                        <AlertTriangle className="h-3 w-3" />
                        Installed (Unverified)
                      </span>
                    ) : (
                      <span className="inline-flex items-center gap-1 rounded-full bg-rose-50 px-2 py-0.5 text-[10px] font-semibold text-rose-700">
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

          <div className="mt-4 rounded-lg border border-amber-200 bg-amber-50/70 p-3 text-xs text-amber-950">
            <div className="font-semibold">
              Image Generation Support (Claude vs. ChatGPT / Google Antigravity)
            </div>
            <p className="mt-1 text-[11px] leading-relaxed text-amber-900">
              <strong>Claude cannot generate raster images natively.</strong>{" "}
              OutWriter&apos;s built-in <code className="font-mono">DESIGN.md</code>{" "}
              vector SVG covers and inline diagrams work with every provider
              (Claude, Codex, Gemini, and local models). If you want raster or
              photorealistic AI-generated images instead, configure{" "}
              <strong>ChatGPT / OpenAI (<code className="font-mono">gpt-image-1</code>)</strong>{" "}
              or <strong>Google Antigravity / Gemini (Imagen / Nano Banana)</strong>{" "}
              in <strong>Articles &amp; Settings &rarr; Publishing &amp; Style</strong>.
            </p>
          </div>
        </div>

        {/* Section 2: Machine Settings & Sidecar CLI Installer */}
        <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-5">
          <h2 className="text-sm font-semibold text-slate-900">
            Machine Runtime &amp; Sidecar CLI
          </h2>

          {machineSettings && (
            <div className="space-y-3 text-xs">
              <label className="flex items-center justify-between rounded-lg bg-slate-50 px-3 py-2.5">
                <div>
                  <div className="font-semibold text-slate-800">
                    Background Scheduler (This Machine)
                  </div>
                  <div className="text-[11px] text-slate-500">
                    Keep running in system tray on window close
                  </div>
                </div>
                <input
                  type="checkbox"
                  checked={machineSettings.scheduler_enabled}
                  onChange={(e) =>
                    void handleUpdateMachine({
                      scheduler_enabled: e.target.checked,
                    })
                  }
                  className="rounded border-slate-300 text-[#4a3fd6]"
                />
              </label>

              <div className="space-y-3">
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Max Concurrent CLIs
                  </label>
                  <input
                    type="number"
                    min={1}
                    max={6}
                    value={machineSettings.max_concurrent_clis}
                    onChange={(e) =>
                      void handleUpdateMachine({
                        max_concurrent_clis: Number(e.target.value),
                      })
                    }
                    className="ow-input mt-1"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Secrets Vault Mode
                  </label>
                  <select
                    value={machineSettings.vault_mode}
                    onChange={(e) =>
                      void handleUpdateMachine({
                        vault_mode: e.target.value as VaultMode,
                      })
                    }
                    className="ow-select mt-1"
                  >
                    <option value="file">AES-256-GCM File Vault</option>
                    <option value="keyring">OS Keychain / Credential Manager</option>
                  </select>
                </div>
              </div>
            </div>
          )}

          <div className="border-t border-slate-100 pt-4">
            <div className="text-xs font-semibold text-slate-900">
              Headless CLI &amp; MCP Server (<code className="font-mono">outwriter</code> / <code className="font-mono">outwriter mcp</code>)
            </div>
            <p className="mt-1 text-[11px] text-slate-500">
              Install the bundled sidecar binary to user PATH (
              <code className="font-mono">~/.local/bin/outwriter</code> on macOS/Linux;{" "}
              <code className="font-mono">%LOCALAPPDATA%\OutWriter\bin</code> on Windows).
            </p>
            <button
              type="button"
              onClick={() => void handleInstallCli()}
              className="ow-btn-primary mt-3 w-full"
            >
              <Terminal className="h-3.5 w-3.5" />
              Install outwriter CLI to PATH
            </button>

            {cliInstall && (
              <div className="mt-2.5 rounded-lg border border-indigo-200 bg-indigo-50 p-2.5 text-[11px] text-indigo-950">
                <div className="font-mono font-semibold">
                  {cliInstall.installed_path}
                </div>
                {cliInstall.shell_hint && (
                  <div className="mt-1 text-indigo-800">
                    {cliInstall.shell_hint}
                  </div>
                )}
              </div>
            )}
          </div>

          <div className="border-t border-slate-100 pt-4">
            <div className="flex items-center justify-between gap-2">
              <div>
                <div className="text-xs font-semibold text-slate-900">
                  Desktop App Updates
                </div>
                <p className="mt-0.5 text-[11px] text-slate-500">
                  Signed in-app updates via GitHub Releases.
                </p>
              </div>
              <button
                type="button"
                disabled={checkingUpdate}
                onClick={async () => {
                  setErrorMessage(null);
                  setCheckingUpdate(true);
                  try {
                    const info = await ipc.checkForAppUpdate();
                    setUpdateInfo(info);
                  } catch (err) {
                    setErrorMessage(formatError(err));
                  } finally {
                    setCheckingUpdate(false);
                  }
                }}
                className="ow-btn-secondary"
              >
                <RefreshCw
                  className={`h-3.5 w-3.5 ${checkingUpdate ? "animate-spin" : ""}`}
                />
                {checkingUpdate ? "Checking..." : "Check for Updates"}
              </button>
            </div>
            {updateInfo && (
              <div className="mt-2.5 flex flex-wrap items-center justify-between gap-2 rounded-lg border border-slate-200 bg-slate-50 p-2.5 text-[11px] text-slate-800">
                <span>
                  {updateInfo.available
                    ? `OutWriter v${updateInfo.version} is available (current v${updateInfo.current_version}).`
                    : `You are on the latest version (v${updateInfo.current_version}).`}
                </span>
                {updateInfo.available && (
                  <button
                    type="button"
                    disabled={installingUpdate}
                    onClick={async () => {
                      setErrorMessage(null);
                      setInstallingUpdate(true);
                      try {
                        await ipc.installAppUpdate();
                      } catch (err) {
                        setErrorMessage(formatError(err));
                        setInstallingUpdate(false);
                      }
                    }}
                    className="ow-btn-primary"
                  >
                    <Download className="h-3 w-3" />
                    {installingUpdate ? "Installing..." : "Install & Restart"}
                  </button>
                )}
              </div>
            )}
          </div>
        </div>
      </div>

      {/* Section 3: AI Model & Local Model Selection */}
      {machineSettings && (
        <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                AI Model &amp; Local Model Selection
              </h2>
              <p className="text-xs text-slate-500">
                Choose your primary provider, connect a local open-weight model server (Ollama, LM Studio, llama.cpp), or override individual CLI models.
              </p>
            </div>
            <button
              type="button"
              onClick={() => void handleSaveModelRouting()}
              className="ow-btn-primary"
            >
              Save Model Routing
            </button>
          </div>

          <div className="mt-4 grid grid-cols-1 gap-6 lg:grid-cols-2">
            <div className="space-y-3">
              <div>
                <label
                  htmlFor="primary-provider-select"
                  className="block text-xs font-medium text-slate-700"
                >
                  Primary Provider Routing
                </label>
                <select
                  id="primary-provider-select"
                  value={modelConfig.preferred_provider}
                  onChange={(e) =>
                    setModelConfig((prev) => ({
                      ...prev,
                      preferred_provider: e.target.value,
                    }))
                  }
                  className="ow-select mt-1"
                >
                  <option value="auto">
                    Auto (Smart Role Routing across ready providers)
                  </option>
                  <option value="local_model">
                    Local Model (Ollama / LM Studio / OpenAI-Compatible)
                  </option>
                  <option value="claude">Claude CLI</option>
                  <option value="codex">Codex CLI (ChatGPT)</option>
                  <option value="gemini">Gemini CLI</option>
                </select>
              </div>

              <div>
                <div className="mb-1.5 text-xs font-medium text-slate-700">
                  Optional Per-CLI <code className="font-mono">--model</code> Overrides
                </div>
                <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
                  <div>
                    <label
                      htmlFor="claude-model-override"
                      className="block text-[11px] text-slate-500"
                    >
                      Claude Model
                    </label>
                    <input
                      id="claude-model-override"
                      type="text"
                      value={modelConfig.cli_models.claude ?? ""}
                      onChange={(e) =>
                        setModelConfig((prev) => ({
                          ...prev,
                          cli_models: {
                            ...prev.cli_models,
                            claude: e.target.value,
                          },
                        }))
                      }
                      placeholder="CLI default"
                      className="ow-input mt-1 font-mono text-xs"
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="codex-model-override"
                      className="block text-[11px] text-slate-500"
                    >
                      Codex Model
                    </label>
                    <input
                      id="codex-model-override"
                      type="text"
                      value={modelConfig.cli_models.codex ?? ""}
                      onChange={(e) =>
                        setModelConfig((prev) => ({
                          ...prev,
                          cli_models: {
                            ...prev.cli_models,
                            codex: e.target.value,
                          },
                        }))
                      }
                      placeholder="CLI default"
                      className="ow-input mt-1 font-mono text-xs"
                    />
                  </div>
                  <div>
                    <label
                      htmlFor="gemini-model-override"
                      className="block text-[11px] text-slate-500"
                    >
                      Gemini Model
                    </label>
                    <input
                      id="gemini-model-override"
                      type="text"
                      value={modelConfig.cli_models.gemini ?? ""}
                      onChange={(e) =>
                        setModelConfig((prev) => ({
                          ...prev,
                          cli_models: {
                            ...prev.cli_models,
                            gemini: e.target.value,
                          },
                        }))
                      }
                      placeholder="CLI default"
                      className="ow-input mt-1 font-mono text-xs"
                    />
                  </div>
                </div>
              </div>
            </div>

            <div className="space-y-3 rounded-xl border border-slate-200 bg-slate-50/60 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <label className="inline-flex items-center gap-2 text-xs font-semibold text-slate-900">
                  <input
                    type="checkbox"
                    checked={modelConfig.local_model.enabled}
                    onChange={(e) =>
                      setModelConfig((prev) => ({
                        ...prev,
                        local_model: {
                          ...prev.local_model,
                          enabled: e.target.checked,
                        },
                      }))
                    }
                    className="rounded border-slate-300 text-[#4a3fd6]"
                  />
                  Enable Local Model Server (Ollama / LM Studio / llama.cpp)
                </label>

                <div className="flex items-center gap-1.5">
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
                    className="rounded border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-700 hover:bg-slate-100"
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
                    className="rounded border border-slate-200 bg-white px-2 py-1 text-[11px] font-medium text-slate-700 hover:bg-slate-100"
                  >
                    LM Studio (1234)
                  </button>
                </div>
              </div>

              <div>
                <label
                  htmlFor="local-model-base-url"
                  className="block text-xs font-medium text-slate-700"
                >
                  OpenAI-Compatible Server Base URL
                </label>
                <div className="mt-1 flex gap-2">
                  <input
                    id="local-model-base-url"
                    type="url"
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
                    onClick={() => void handleDetectLocalModels()}
                    className="ow-btn-secondary"
                  >
                    {detectingLocal ? "Detecting..." : "Detect Models"}
                  </button>
                </div>
              </div>

              {detectedLocalModels.length > 0 && (
                <div>
                  <label
                    htmlFor="detected-local-model-select"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Detected Local Model
                  </label>
                  <select
                    id="detected-local-model-select"
                    aria-label="Detected Local Model"
                    value={
                      detectedLocalModels.includes(
                        modelConfig.local_model.model
                      )
                        ? modelConfig.local_model.model
                        : ""
                    }
                    onChange={(e) => {
                      const val = e.target.value;
                      if (val) {
                        setModelConfig((prev) => ({
                          ...prev,
                          local_model: { ...prev.local_model, model: val },
                        }));
                      }
                    }}
                    className="ow-select mt-1 font-mono text-xs"
                  >
                    <option value="">Select a detected model...</option>
                    {detectedLocalModels.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                </div>
              )}

              <div>
                <label
                  htmlFor="local-model-name"
                  className="block text-xs font-medium text-slate-700"
                >
                  Local Model ID
                </label>
                <input
                  id="local-model-name"
                  type="text"
                  value={modelConfig.local_model.model}
                  onChange={(e) =>
                    setModelConfig((prev) => ({
                      ...prev,
                      local_model: {
                        ...prev.local_model,
                        model: e.target.value,
                      },
                    }))
                  }
                  placeholder="e.g. qwen2.5:32b, llama3.3:70b, gemma3:27b"
                  className="ow-input mt-1 font-mono text-xs"
                />
              </div>
            </div>
          </div>
        </div>
      )}

      {/* Section 4: CMS Publishers */}
      {product ? (
        <div className="grid grid-cols-1 items-start gap-6 lg:grid-cols-12">
          <form
            onSubmit={handleAddIntegration}
            className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-5"
          >
            <h2 className="text-sm font-semibold text-slate-900">
              Add CMS Publisher ({product.name})
            </h2>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Publisher Kind
              </label>
              <select
                value={kind}
                onChange={(e) => setKind(e.target.value as IntegrationKind)}
                className="ow-select mt-1"
              >
                <option value="outrank_webhook">Outrank Bearer Webhook</option>
                <option value="sanity">Sanity CMS (Direct API + CDN Assets)</option>
                <option value="payload">Payload CMS (Direct REST + Media)</option>
                <option value="local_markdown">Local Markdown + Frontmatter</option>
                <option value="wordpress">WordPress REST API</option>
              </select>
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Integration Name
              </label>
              <input
                type="text"
                required
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="e.g. Production Blog CMS"
                className="ow-input mt-1"
              />
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                {kind === "outrank_webhook"
                  ? "Webhook Endpoint URL (POST /api/outrank)"
                  : kind === "local_markdown"
                    ? "Local Output Directory"
                    : kind === "sanity"
                      ? "Sanity Project ID"
                      : kind === "payload"
                        ? "Payload CMS Site Base URL"
                        : "WordPress Site URL"}
              </label>
              <input
                type="text"
                required
                value={endpointOrDir}
                onChange={(e) => setEndpointOrDir(e.target.value)}
                placeholder={
                  kind === "outrank_webhook"
                    ? "https://example.com/api/outrank"
                    : kind === "local_markdown"
                      ? "./content/blog"
                      : kind === "sanity"
                        ? "abc123xy"
                        : "https://www.example.com"
                }
                className="ow-input mt-1 font-mono text-xs"
              />
            </div>

            {kind === "sanity" && (
              <div className="grid grid-cols-2 gap-2.5">
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Dataset
                  </label>
                  <input
                    type="text"
                    value={sanityDataset}
                    onChange={(e) => setSanityDataset(e.target.value)}
                    placeholder="production"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Document Type (<code className="font-mono">_type</code>)
                  </label>
                  <input
                    type="text"
                    value={sanityDocType}
                    onChange={(e) => setSanityDocType(e.target.value)}
                    placeholder="post"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label
                    htmlFor="sanity-body-field"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Body Field
                  </label>
                  <input
                    id="sanity-body-field"
                    type="text"
                    value={sanityBodyField}
                    onChange={(e) => setSanityBodyField(e.target.value)}
                    placeholder="body"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label
                    htmlFor="sanity-body-format"
                    className="block text-xs font-medium text-slate-700"
                  >
                    Body Format
                  </label>
                  <select
                    id="sanity-body-format"
                    value={sanityBodyFormat}
                    onChange={(e) =>
                      setSanityBodyFormat(
                        e.target.value as "portable_text" | "markdown" | "html"
                      )
                    }
                    className="ow-select mt-1 text-xs"
                  >
                    <option value="portable_text">Portable Text (JSON)</option>
                    <option value="markdown">Markdown String</option>
                    <option value="html">HTML String</option>
                  </select>
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Image Block Type
                  </label>
                  <input
                    type="text"
                    value={sanityImageBlockType}
                    onChange={(e) => setSanityImageBlockType(e.target.value)}
                    placeholder="image"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Code Block Type (Optional)
                  </label>
                  <input
                    type="text"
                    value={sanityCodeBlockType}
                    onChange={(e) => setSanityCodeBlockType(e.target.value)}
                    placeholder="code or codeBlock"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Table Block Type (Optional)
                  </label>
                  <input
                    type="text"
                    value={sanityTableBlockType}
                    onChange={(e) => setSanityTableBlockType(e.target.value)}
                    placeholder="table"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Public Blog URL Prefix (Optional)
                  </label>
                  <input
                    type="text"
                    value={sanityBlogPrefix}
                    onChange={(e) => setSanityBlogPrefix(e.target.value)}
                    placeholder="https://example.com/blog"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
              </div>
            )}

            {kind === "payload" && (
              <div className="grid grid-cols-2 gap-2.5">
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Posts Collection Slug
                  </label>
                  <input
                    type="text"
                    value={payloadCollection}
                    onChange={(e) => setPayloadCollection(e.target.value)}
                    placeholder="posts or blogs"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Media Collection Slug
                  </label>
                  <input
                    type="text"
                    value={payloadMediaCollection}
                    onChange={(e) => setPayloadMediaCollection(e.target.value)}
                    placeholder="media"
                    className="ow-input mt-1 font-mono text-xs"
                  />
                </div>
                <div className="col-span-2">
                  <label className="block text-xs font-medium text-slate-700">
                    Auth Header Scheme
                  </label>
                  <select
                    value={payloadAuthScheme}
                    onChange={(e) => setPayloadAuthScheme(e.target.value)}
                    className="ow-select mt-1"
                  >
                    <option value="api_key">
                      Payload Users API Key (Recommended)
                    </option>
                    <option value="bearer">Bearer / JWT Token</option>
                  </select>
                  <p className="mt-1 text-[11px] text-slate-500">
                    {payloadAuthScheme === "api_key"
                      ? "Sends Authorization: users API-Key <key>"
                      : "Sends Authorization: Bearer <token>"}
                  </p>
                </div>
              </div>
            )}

            {kind === "wordpress" && (
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  WordPress Username
                </label>
                <input
                  type="text"
                  value={wpUsername}
                  onChange={(e) => setWpUsername(e.target.value)}
                  className="ow-input mt-1"
                />
              </div>
            )}

            {kind !== "local_markdown" && (
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  {kind === "outrank_webhook"
                    ? "Bearer Access Token"
                    : kind === "sanity"
                      ? "Sanity API Write Token"
                      : kind === "payload"
                        ? "Payload API Key / Bearer Token"
                        : "Application Password"}
                </label>
                <input
                  type="password"
                  value={secretToken}
                  onChange={(e) => setSecretToken(e.target.value)}
                  placeholder="Stored encrypted in local Vault"
                  className="ow-input mt-1"
                />
              </div>
            )}

            <div className="flex items-center gap-4 text-xs">
              <label className="inline-flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={isDefault}
                  onChange={(e) => setIsDefault(e.target.checked)}
                />
                Default publisher
              </label>
              <label className="inline-flex items-center gap-1.5">
                <input
                  type="checkbox"
                  checked={handlesUpdates}
                  onChange={(e) => setHandlesUpdates(e.target.checked)}
                />
                Handles <code className="font-mono">update_article</code>
              </label>
            </div>

            <button
              type="submit"
              className="ow-btn-primary w-full"
            >
              <Plus className="h-3.5 w-3.5" />
              Save Integration
            </button>
          </form>

          <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs lg:col-span-7">
            <h2 className="text-sm font-semibold text-slate-900">
              Configured Publishers ({integrations.length})
            </h2>
            {integrations.length === 0 ? (
              <p className="mt-4 text-xs text-slate-500">
                No CMS publishers configured yet for {product.name}. Add one on the left to enable publishing.
              </p>
            ) : (
              <div className="mt-3 divide-y divide-slate-100">
                {integrations.map((intg) => (
                  <div
                    key={intg.id}
                    className="flex flex-wrap items-center justify-between gap-3 py-3.5"
                  >
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-2">
                        <Webhook className="h-4 w-4 shrink-0 text-[#4a3fd6]" />
                        <span className="text-sm font-semibold text-slate-900">
                          {intg.name}
                        </span>
                        <span className="rounded-full bg-slate-100 px-2 py-0.5 text-[10px] font-semibold text-slate-700">
                          {KIND_LABELS[intg.kind]}
                        </span>
                        {intg.is_default && (
                          <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-semibold text-[#4a3fd6]">
                            Default
                          </span>
                        )}
                      </div>
                      <div className="mt-1 break-all font-mono text-[11px] text-slate-500">
                        {intg.config_json}
                      </div>
                    </div>

                    <div className="flex items-center gap-2">
                      {intg.kind === "outrank_webhook" && (
                        <button
                          type="button"
                          onClick={() => void handleTestDelivery(intg.id)}
                          className="inline-flex items-center gap-1 rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
                        >
                          <Send className="h-3 w-3" />
                          Send Test Delivery
                        </button>
                      )}
                      <button
                        type="button"
                        aria-label={`Delete integration ${intg.name}`}
                        onClick={async () => {
                          setErrorMessage(null);
                          try {
                            await ipc.deleteIntegration(intg.id);
                            await loadIntegrations();
                          } catch (err) {
                            setErrorMessage(formatError(err));
                          }
                        }}
                        className="rounded p-1.5 text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>
      ) : (
        <div className="rounded-xl border border-slate-200 bg-white p-5 text-xs text-slate-600 shadow-xs">
          Create a product workspace first in <strong>Home</strong> to configure per-product CMS publishers (Payload, Sanity, WordPress, webhooks, or local Markdown).
        </div>
      )}
    </div>
  );
}
