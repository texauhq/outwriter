import React, { useCallback, useEffect, useState } from "react";
import {
  CheckCircle2,
  Download,
  Globe,
  Link2,
  Plus,
  RefreshCw,
  Save,
  Star,
  Trash2,
  Upload,
} from "lucide-react";
import {
  Competitor,
  GscAuthMode,
  GscConnection,
  LinkTarget,
  Product,
  TargetAudience,
  WorkspaceBundle,
  formatError,
  ipc,
} from "../lib/ipc";

interface SettingsViewProps {
  product: Product;
  initialTab?: SettingsTab;
  onProductSaved: (product: Product) => void;
}

export type SettingsTab =
  | "business"
  | "publishing"
  | "links"
  | "gsc"
  | "storage";

const ALL_DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

export default function SettingsView({
  product,
  initialTab,
  onProductSaved,
}: SettingsViewProps): React.ReactElement {
  const [tab, setTab] = useState<SettingsTab>(initialTab ?? "business");

  useEffect(() => {
    if (initialTab) {
      setTab(initialTab);
    }
  }, [initialTab]);
  const [draft, setDraft] = useState<Product>(product);
  const [competitors, setCompetitors] = useState<Competitor[]>([]);
  const [audiences, setAudiences] = useState<TargetAudience[]>([]);
  const [links, setLinks] = useState<LinkTarget[]>([]);
  const [gsc, setGsc] = useState<GscConnection | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  // Competitor & Audience forms
  const [compName, setCompName] = useState<string>("");
  const [compDomain, setCompDomain] = useState<string>("");
  const [audName, setAudName] = useState<string>("");
  const [audDesc, setAudDesc] = useState<string>("");

  // Manual Link Target form
  const [manualUrl, setManualUrl] = useState<string>("");
  const [syncingDesign, setSyncingDesign] = useState<boolean>(false);
  const [manualTitle, setManualTitle] = useState<string>("");
  const [manualAnchors, setManualAnchors] = useState<string>("");

  // GSC form
  const [gscProp, setGscProp] = useState<string>("");
  const [gscMode, setGscMode] = useState<GscAuthMode>("service_account");

  // Brand logo previews
  const [logoLightPreview, setLogoLightPreview] = useState<string | null>(null);
  const [logoDarkPreview, setLogoDarkPreview] = useState<string | null>(null);
  const [logoBusy, setLogoBusy] = useState<"light" | "dark" | null>(null);
  const [gscEmail, setGscEmail] = useState<string>("");
  const [gscCredsJson, setGscCredsJson] = useState<string>("");
  const [syncingGsc, setSyncingGsc] = useState<boolean>(false);

  // Asset store & workspace bundle JSON
  const [s3Endpoint, setS3Endpoint] = useState<string>("");
  const [s3Bucket, setS3Bucket] = useState<string>("");
  const [s3Region, setS3Region] = useState<string>("auto");
  const [s3PublicBase, setS3PublicBase] = useState<string>("");
  const [s3Prefix, setS3Prefix] = useState<string>("");
  const [s3AccessKeyId, setS3AccessKeyId] = useState<string>("");
  const [s3SecretAccessKey, setS3SecretAccessKey] = useState<string>("");
  const [bundleJsonText, setBundleJsonText] = useState<string>("");

  useEffect(() => {
    setDraft(product);
    setS3AccessKeyId("");
    setS3SecretAccessKey("");
    setErrorMessage(null);
    try {
      const cfg = JSON.parse(product.asset_store_config_json || "{}") as Record<
        string,
        unknown
      >;
      setS3Endpoint(typeof cfg.endpoint_url === "string" ? cfg.endpoint_url : "");
      setS3Bucket(typeof cfg.bucket === "string" ? cfg.bucket : "");
      setS3Region(typeof cfg.region === "string" && cfg.region ? cfg.region : "auto");
      setS3PublicBase(
        typeof cfg.public_base_url === "string" ? cfg.public_base_url : ""
      );
      setS3Prefix(typeof cfg.key_prefix === "string" ? cfg.key_prefix : "");
    } catch {
      setS3Endpoint("");
      setS3Bucket("");
      setS3Region("auto");
      setS3PublicBase("");
      setS3Prefix("");
    }
  }, [product]);

  const loadRelations = useCallback(async () => {
    try {
      const [comps, auds, lnks, gscConn] = await Promise.all([
        ipc.listCompetitors(product.id),
        ipc.listTargetAudiences(product.id),
        ipc.listLinkTargets(product.id),
        ipc.getGscConnection(product.id),
      ]);
      setCompetitors(comps);
      setAudiences(auds);
      setLinks(lnks);
      setGsc(gscConn);
      if (gscConn) {
        setGscProp(gscConn.property_url);
        setGscMode(gscConn.auth_mode);
        setGscEmail(gscConn.account_email ?? "");
      } else {
        setGscProp(
          `sc-domain:${product.website_url.replace(/^https?:\/\//, "")}`
        );
        setGscEmail("");
      }
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id, product.website_url]);

  useEffect(() => {
    void loadRelations();
  }, [loadRelations]);

  useEffect(() => {
    let cancelled = false;
    const loadPreviews = async () => {
      try {
        const [lightUrl, darkUrl] = await Promise.all([
          draft.logo_light_path
            ? ipc.readLocalAssetDataUrl(draft.logo_light_path)
            : Promise.resolve(null),
          draft.logo_dark_path
            ? ipc.readLocalAssetDataUrl(draft.logo_dark_path)
            : Promise.resolve(null),
        ]);
        if (!cancelled) {
          setLogoLightPreview(lightUrl);
          setLogoDarkPreview(darkUrl);
        }
      } catch {
        if (!cancelled) {
          setLogoLightPreview(null);
          setLogoDarkPreview(null);
        }
      }
    };
    void loadPreviews();
    return () => {
      cancelled = true;
    };
  }, [draft.logo_light_path, draft.logo_dark_path]);

  const handleUploadLogo = (variant: "light" | "dark", file: File) => {
    setLogoBusy(variant);
    setErrorMessage(null);
    const reader = new FileReader();
    reader.onload = async () => {
      try {
        const result = typeof reader.result === "string" ? reader.result : "";
        const updated = await ipc.uploadProductLogo(
          product.id,
          variant,
          file.name,
          result
        );
        setDraft(updated);
        onProductSaved(updated);
        setToast(
          `Uploaded ${variant === "light" ? "primary" : "dark-background"} brand logo.`
        );
      } catch (err) {
        setErrorMessage(formatError(err));
      } finally {
        setLogoBusy(null);
      }
    };
    reader.onerror = () => {
      setLogoBusy(null);
      setErrorMessage("Failed to read selected logo file.");
    };
    reader.readAsDataURL(file);
  };

  const handleDeleteLogo = async (variant: "light" | "dark") => {
    setLogoBusy(variant);
    setErrorMessage(null);
    try {
      const updated = await ipc.deleteProductLogo(product.id, variant);
      setDraft(updated);
      onProductSaved(updated);
      setToast(
        `Removed ${variant === "light" ? "primary" : "dark-background"} brand logo.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setLogoBusy(null);
    }
  };

  const publishDays: string[] = (() => {
    try {
      return JSON.parse(draft.publish_days_json || "[]") as string[];
    } catch {
      return ["Tue", "Fri"];
    }
  })();

  const togglePublishDay = (day: string) => {
    const next = publishDays.includes(day)
      ? publishDays.filter((d) => d !== day)
      : [...publishDays, day];
    setDraft({ ...draft, publish_days_json: JSON.stringify(next) });
  };

  const existingS3SecretRef: string | null = (() => {
    try {
      const parsed = JSON.parse(draft.asset_store_config_json || "{}") as Record<
        string,
        unknown
      >;
      return typeof parsed.secret_ref === "string" && parsed.secret_ref.trim()
        ? parsed.secret_ref.trim()
        : null;
    } catch {
      return null;
    }
  })();

  const handleSaveProduct = async () => {
    setErrorMessage(null);
    setToast(null);
    try {
      let existingCfg: Record<string, unknown> = {};
      try {
        const parsed = JSON.parse(
          draft.asset_store_config_json || "{}"
        ) as unknown;
        if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) {
          existingCfg = parsed as Record<string, unknown>;
        }
      } catch {
        existingCfg = {};
      }

      const endpoint = s3Endpoint.trim();
      const bucket = s3Bucket.trim();
      const publicBase = s3PublicBase.trim();
      const region = s3Region.trim() || "auto";
      const prefix = s3Prefix.trim();
      const accessKey = s3AccessKeyId.trim();
      const secretKey = s3SecretAccessKey.trim();

      if ((accessKey && !secretKey) || (!accessKey && secretKey)) {
        setErrorMessage(
          "Provide both S3 Access Key ID and Secret Access Key."
        );
        return;
      }

      let assetJson: string;
      const allS3Blank = !endpoint && !bucket && !publicBase;
      const allS3Filled = Boolean(endpoint && bucket && publicBase);

      if (allS3Blank) {
        assetJson = "{}";
      } else if (!allS3Filled) {
        setErrorMessage(
          "Incomplete S3/R2 configuration: provide Endpoint URL, Bucket Name, and Public HTTPS Base URL, or clear all three to disable S3 storage."
        );
        return;
      } else {
        let secretRef =
          typeof existingCfg.secret_ref === "string" &&
          existingCfg.secret_ref.trim()
            ? existingCfg.secret_ref.trim()
            : "";

        if (accessKey && secretKey) {
          secretRef = await ipc.saveS3Credentials(
            product.id,
            accessKey,
            secretKey
          );
          setS3AccessKeyId("");
          setS3SecretAccessKey("");
        }

        if (!secretRef) {
          setErrorMessage(
            "S3/R2 credentials required: provide S3 Access Key ID and Secret Access Key before saving S3 storage settings."
          );
          return;
        }

        const mergedCfg: Record<string, unknown> = {
          ...existingCfg,
          endpoint_url: endpoint,
          bucket,
          region,
          public_base_url: publicBase,
          secret_ref: secretRef,
        };
        if (prefix) {
          mergedCfg.key_prefix = prefix;
        } else {
          delete mergedCfg.key_prefix;
        }
        assetJson = JSON.stringify(mergedCfg);
      }

      const saved = await ipc.upsertProduct({
        ...draft,
        asset_store_config_json: assetJson,
      });
      setDraft(saved);
      onProductSaved(saved);
      setToast(`Saved settings for ${saved.name}.`);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleAddCompetitor = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!compName.trim() || !compDomain.trim()) return;
    setErrorMessage(null);
    try {
      await ipc.upsertCompetitor({
        id: "",
        product_id: product.id,
        name: compName.trim(),
        domain: compDomain.trim(),
        created_at: "",
        updated_at: "",
      });
      setCompName("");
      setCompDomain("");
      await loadRelations();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleAddAudience = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!audName.trim()) return;
    setErrorMessage(null);
    try {
      await ipc.upsertTargetAudience({
        id: "",
        product_id: product.id,
        persona_name: audName.trim(),
        description: audDesc.trim(),
        created_at: "",
        updated_at: "",
      });
      setAudName("");
      setAudDesc("");
      await loadRelations();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleSyncSitemaps = async (includePortfolio: boolean) => {
    setErrorMessage(null);
    try {
      const summary = await ipc.syncLinkTargets(product.id, includePortfolio);
      await loadRelations();
      setToast(
        `Synced ${summary.sitemaps_fetched} sitemap(s): ${summary.urls_discovered} URLs (+${summary.targets_inserted} new).`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleExtractDesignMd = async () => {
    setErrorMessage(null);
    setSyncingDesign(true);
    try {
      const res = await ipc.syncProductDesignSystem(product.id, true);
      setDraft(res.product);
      onProductSaved(res.product);
      setToast(
        `Extracted ${res.tokens.theme_mode} DESIGN.md schema (${res.tokens.primary_accent}) from ${res.product.website_url}.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSyncingDesign(false);
    }
  };

  const handleAddManualLink = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!manualUrl.trim()) return;
    setErrorMessage(null);
    try {
      await ipc.upsertLinkTarget({
        id: null,
        product_id: product.id,
        url: manualUrl.trim(),
        title: manualTitle.trim() || null,
        anchor_texts: manualAnchors
          .split(",")
          .map((a) => a.trim())
          .filter(Boolean),
        is_prioritized: true,
      });
      setManualUrl("");
      setManualTitle("");
      setManualAnchors("");
      await loadRelations();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleSaveGsc = async (e: React.FormEvent) => {
    e.preventDefault();
    setErrorMessage(null);
    try {
      const now = new Date().toISOString();
      const saved = await ipc.upsertGscConnection(
        {
          id: gsc?.id ?? "",
          product_id: product.id,
          property_url: gscProp.trim(),
          auth_mode: gscMode,
          account_email: gscEmail.trim() || null,
          secret_ref:
            gscMode === "composio"
              ? "composio_cli"
              : (gsc?.secret_ref && gsc.secret_ref !== "composio_cli"
                  ? gsc.secret_ref
                  : `gsc_${product.id}`),
          last_synced_at: gsc?.last_synced_at ?? null,
          last_error: null,
          created_at: gsc?.created_at ?? now,
          updated_at: now,
        },
        gscMode === "composio" ? null : gscCredsJson.trim() || null
      );
      setGsc(saved);
      setGscCredsJson("");
      setToast(
        `Saved Google Search Console connection (${saved.property_url} via ${saved.auth_mode}).`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleSyncGscNow = async () => {
    setErrorMessage(null);
    setSyncingGsc(true);
    try {
      const metrics = await ipc.syncGsc(product.id);
      await loadRelations();
      setToast(`Synced ${metrics.length} GSC pages over the last 28 days.`);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setSyncingGsc(false);
    }
  };

  const handleExportBundle = async () => {
    setErrorMessage(null);
    try {
      const bundle = await ipc.exportProductBundle(product.id);
      setBundleJsonText(JSON.stringify(bundle, null, 2));
      setToast(
        "Exported .outwriter.json workspace bundle (excludes machine_settings.scheduler_enabled)."
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleImportBundle = async () => {
    if (!bundleJsonText.trim()) return;
    setErrorMessage(null);
    setToast(null);
    try {
      const rawParsed: unknown = JSON.parse(bundleJsonText);
      if (!rawParsed || typeof rawParsed !== "object" || Array.isArray(rawParsed)) {
        throw new Error("Invalid workspace bundle JSON: expected an object.");
      }
      const parsed = rawParsed as WorkspaceBundle;
      const stats = await ipc.importProductBundle(parsed, null);
      const products = await ipc.listProducts();
      const refreshed =
        products.find((p) => p.id === (parsed.product?.id ?? product.id)) ??
        products.find((p) => p.id === product.id);
      if (refreshed) {
        setDraft(refreshed);
        onProductSaved(refreshed);
      }
      await loadRelations();
      setToast(
        `Merged workspace bundle: ${stats.inserted} inserted, ${stats.updated} updated, ${stats.skipped_older} older skipped.`
      );
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  return (
    <div className="mx-auto max-w-6xl space-y-5 p-6">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Product &amp; Articles Settings
          </h1>
          <p className="text-xs text-slate-500">
            Publishing cadence, tone, visual styles, internal link targets, GSC, and S3/R2 storage for{" "}
            <span className="font-medium text-slate-700">{product.name}</span>.
          </p>
        </div>

        <button
          type="button"
          onClick={() => void handleSaveProduct()}
          className="ow-btn-primary"
        >
          <Save className="h-3.5 w-3.5" />
          Save Settings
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

      {toast && (
        <div className="flex items-center gap-2 rounded-lg border border-emerald-200 bg-emerald-50 px-4 py-2.5 text-xs font-medium text-emerald-900">
          <CheckCircle2 className="h-4 w-4 text-emerald-600" />
          {toast}
        </div>
      )}

      {/* Settings Sub-Tabs */}
      <div className="flex flex-wrap gap-1.5 border-b border-slate-200 pb-2.5">
        {(
          [
            ["business", "Business & Audience/Competitors"],
            ["publishing", "Publishing & Style"],
            ["links", "Internal Link Targets"],
            ["gsc", "Google Search Console"],
            ["storage", "Asset Storage & Workspace Sync"],
          ] as const
        ).map(([key, label]) => (
          <button
            key={key}
            type="button"
            onClick={() => setTab(key)}
            className={`whitespace-nowrap rounded-lg px-3.5 py-2 text-xs font-medium transition-colors ${
              tab === key
                ? "bg-[#4a3fd6] text-white"
                : "text-slate-600 hover:bg-slate-100"
            }`}
          >
            {label}
          </button>
        ))}
      </div>

      {tab === "business" && (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
          <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              Product Profile
            </h2>
            <div>
              <label className="block text-xs font-medium text-slate-700">
                Product Name
              </label>
              <input
                type="text"
                value={draft.name}
                onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-xs"
              />
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-700">
                Website URL
              </label>
              <input
                type="url"
                value={draft.website_url}
                onChange={(e) =>
                  setDraft({ ...draft, website_url: e.target.value })
                }
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-xs"
              />
            </div>
            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Language
                </label>
                <input
                  type="text"
                  value={draft.language}
                  onChange={(e) =>
                    setDraft({ ...draft, language: e.target.value })
                  }
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-xs"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Target Country
                </label>
                <input
                  type="text"
                  value={draft.country}
                  onChange={(e) =>
                    setDraft({ ...draft, country: e.target.value })
                  }
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 text-xs"
                />
              </div>
            </div>
            <div>
              <label className="block text-xs font-medium text-slate-700">
                Product Summary &amp; Value Proposition
              </label>
              <textarea
                rows={4}
                value={draft.description_md}
                onChange={(e) =>
                  setDraft({ ...draft, description_md: e.target.value })
                }
                className="mt-1 w-full rounded-lg border border-slate-300 p-2.5 text-xs"
              />
            </div>
          </div>

          <div className="space-y-5">
            {/* Competitors */}
            <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
              <h2 className="text-sm font-semibold text-slate-900">
                Competitors ({competitors.length})
              </h2>
              <form
                onSubmit={handleAddCompetitor}
                className="mt-2.5 flex gap-2"
              >
                <input
                  type="text"
                  value={compName}
                  onChange={(e) => setCompName(e.target.value)}
                  placeholder="Name (e.g. Apollo)"
                  className="w-1/3 rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs"
                />
                <input
                  type="text"
                  value={compDomain}
                  onChange={(e) => setCompDomain(e.target.value)}
                  placeholder="Domain (apollo.io)"
                  className="flex-1 rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs"
                />
                <button
                  type="submit"
                  className="ow-btn-primary"
                >
                  <Plus className="h-3.5 w-3.5" />
                  Add
                </button>
              </form>
              <div className="mt-3 divide-y divide-slate-100">
                {competitors.map((c) => (
                  <div
                    key={c.id}
                    className="flex items-center justify-between py-2 text-xs"
                  >
                    <span>
                      <strong className="text-slate-900">{c.name}</strong> ·{" "}
                      <span className="text-slate-500">{c.domain}</span>
                    </span>
                    <button
                      type="button"
                      onClick={async () => {
                        setErrorMessage(null);
                        try {
                          await ipc.deleteCompetitor(c.id);
                          await loadRelations();
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        }
                      }}
                      className="text-slate-400 hover:text-rose-600"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            </div>

            {/* Target Audiences */}
            <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
              <h2 className="text-sm font-semibold text-slate-900">
                Target Personas ({audiences.length})
              </h2>
              <form
                onSubmit={handleAddAudience}
                className="mt-2.5 space-y-2"
              >
                <div className="flex gap-2">
                  <input
                    type="text"
                    value={audName}
                    onChange={(e) => setAudName(e.target.value)}
                    placeholder="Persona (e.g. GTM Engineers)"
                    className="flex-1 rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs"
                  />
                  <button
                    type="submit"
                    className="ow-btn-primary"
                  >
                    Add Persona
                  </button>
                </div>
                <input
                  type="text"
                  value={audDesc}
                  onChange={(e) => setAudDesc(e.target.value)}
                  placeholder="Jobs-to-be-done & evaluation criteria..."
                  className="w-full rounded-lg border border-slate-300 px-2.5 py-1.5 text-xs"
                />
              </form>
              <div className="mt-3 divide-y divide-slate-100">
                {audiences.map((a) => (
                  <div
                    key={a.id}
                    className="flex items-center justify-between py-2 text-xs"
                  >
                    <div>
                      <div className="font-semibold text-slate-900">
                        {a.persona_name}
                      </div>
                      <div className="text-[11px] text-slate-500">
                        {a.description}
                      </div>
                    </div>
                    <button
                      type="button"
                      onClick={async () => {
                        setErrorMessage(null);
                        try {
                          await ipc.deleteTargetAudience(a.id);
                          await loadRelations();
                        } catch (err) {
                          setErrorMessage(formatError(err));
                        }
                      }}
                      className="text-slate-400 hover:text-rose-600"
                    >
                      <Trash2 className="h-3.5 w-3.5" />
                    </button>
                  </div>
                ))}
              </div>
            </div>
          </div>
        </div>
      )}

      {tab === "publishing" && (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
          <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              Schedule, Tone &amp; Editorial Instructions
            </h2>

            <div>
              <span className="block text-xs font-medium text-slate-700">
                Publish Days (UTC)
              </span>
              <div className="mt-1.5 flex flex-wrap gap-1.5">
                {ALL_DAYS.map((day) => (
                  <button
                    key={day}
                    type="button"
                    onClick={() => togglePublishDay(day)}
                    className={`rounded-lg px-2.5 py-1 text-xs font-medium ${
                      publishDays.includes(day)
                        ? "bg-[#4a3fd6] text-white"
                        : "bg-slate-100 text-slate-600"
                    }`}
                  >
                    {day}
                  </button>
                ))}
              </div>
            </div>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Publish Hour (0–23 UTC)
                </label>
                <input
                  type="number"
                  min={0}
                  max={23}
                  value={draft.publish_hour_utc}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      publish_hour_utc: Number(e.target.value),
                    })
                  }
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
                />
              </div>
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Target Internal Links
                </label>
                <input
                  type="number"
                  min={1}
                  max={10}
                  value={draft.internal_links_count}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      internal_links_count: Number(e.target.value),
                    })
                  }
                  className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
                />
              </div>
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Tone &amp; Style
              </label>
              <input
                type="text"
                value={draft.tone_and_style}
                onChange={(e) =>
                  setDraft({ ...draft, tone_and_style: e.target.value })
                }
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
              />
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Global Article Instructions
              </label>
              <textarea
                rows={3}
                value={draft.global_article_instructions}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    global_article_instructions: e.target.value,
                  })
                }
                className="mt-1 w-full rounded-lg border border-slate-300 p-2.5 text-xs"
              />
            </div>

            <div>
              <label className="block text-xs font-medium text-slate-700">
                Style Sample Article URLs (JSON Array)
              </label>
              <input
                type="text"
                value={draft.style_sample_articles_json}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    style_sample_articles_json: e.target.value,
                  })
                }
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-1.5 font-mono text-xs"
              />
            </div>
          </div>

          <div className="space-y-4 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              Visual Pipeline &amp; Content Toggles
            </h2>

            <div className="grid grid-cols-2 gap-3">
              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Brand Accent Color
                </label>
                <div className="mt-1 flex items-center gap-2">
                  <input
                    type="color"
                    value={draft.brand_color || "#4a3fd6"}
                    onChange={(e) =>
                      setDraft({ ...draft, brand_color: e.target.value })
                    }
                    className="h-8 w-10 rounded border border-slate-300"
                  />
                  <input
                    type="text"
                    value={draft.brand_color}
                    onChange={(e) =>
                      setDraft({ ...draft, brand_color: e.target.value })
                    }
                    className="flex-1 rounded-lg border border-slate-300 px-2.5 py-1.5 font-mono text-xs"
                  />
                </div>
              </div>

              <div>
                <label className="block text-xs font-medium text-slate-700">
                  Default Cover Layout
                </label>
                <select
                  value={draft.featured_image_style}
                  onChange={(e) =>
                    setDraft({
                      ...draft,
                      featured_image_style: e.target.value,
                    })
                  }
                  className="ow-select mt-1"
                >
                  <option value="signature">Signature</option>
                  <option value="sketch_cover">Sketch</option>
                  <option value="editorial_collage">Editorial Collage</option>
                  <option value="blueprint">Blueprint</option>
                </select>
              </div>
            </div>

            <div>
              <label
                htmlFor="settings-image-provider"
                className="block text-xs font-medium text-slate-700"
              >
                Image Generation Provider
              </label>
              <select
                id="settings-image-provider"
                value={draft.image_provider}
                onChange={(e) =>
                  setDraft({ ...draft, image_provider: e.target.value })
                }
                className="ow-select mt-1"
              >
                <option value="deterministic_svg">
                  Built-in Brand SVG &rarr; 2x WebP (Works with Claude, Codex, Gemini, or Local Models)
                </option>
                <option value="external_image_api">
                  External Raster Image API (ChatGPT gpt-image-1 / OpenAI-compatible)
                </option>
              </select>
              <div className="mt-2 rounded-lg border border-amber-200 bg-amber-50/70 px-3 py-2 text-[11px] leading-relaxed text-amber-950">
                <strong>Claude cannot generate raster images natively.</strong>{" "}
                Keep <strong>Built-in Brand SVG</strong> (default) to render{" "}
                <code className="font-mono">DESIGN.md</code> covers &amp; diagrams
                with any model, or use <strong>ChatGPT / OpenAI</strong> or{" "}
                <strong>Google Antigravity / Gemini</strong> when you want raster AI artwork.
              </div>
            </div>

            <div className="rounded-lg border border-slate-200 bg-slate-50/70 p-3.5 space-y-3">
              <div className="flex items-center justify-between gap-2">
                <div>
                  <h3 className="text-xs font-semibold text-slate-900">
                    Brand Logo for Covers
                  </h3>
                  <p className="text-[11px] text-slate-500">
                    Composited deterministically onto all generated blog covers
                    (SVG, PNG, or WebP).
                  </p>
                </div>
              </div>

              <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                {(
                  [
                    {
                      variant: "light" as const,
                      label: "Primary Logo (Light Covers)",
                      path: draft.logo_light_path,
                      preview: logoLightPreview,
                      bgClass: "bg-white border-slate-200",
                    },
                    {
                      variant: "dark" as const,
                      label: "Dark-Background Logo (Optional)",
                      path: draft.logo_dark_path,
                      preview: logoDarkPreview,
                      bgClass: "bg-slate-900 border-slate-700",
                    },
                  ] as const
                ).map((slot) => (
                  <div
                    key={slot.variant}
                    className="rounded-lg border border-slate-200 bg-white p-2.5 space-y-2"
                  >
                    <div className="text-[11px] font-medium text-slate-700">
                      {slot.label}
                    </div>
                    <div
                      className={`flex h-12 items-center justify-center rounded border px-2 ${slot.bgClass}`}
                    >
                      {slot.preview ? (
                        <img
                          src={slot.preview}
                          alt={`${slot.label} preview`}
                          className="max-h-9 max-w-full object-contain"
                        />
                      ) : (
                        <span className="text-[10px] text-slate-400">
                          {slot.path ? "Preview loading..." : "No logo uploaded"}
                        </span>
                      )}
                    </div>
                    <div className="flex items-center gap-2">
                      <label className="ow-btn-secondary cursor-pointer py-1 text-[11px]">
                        <Upload className="h-3 w-3" />
                        {logoBusy === slot.variant
                          ? "Uploading..."
                          : slot.path
                            ? "Replace"
                            : "Upload"}
                        <input
                          type="file"
                          accept=".svg,.png,.webp,image/svg+xml,image/png,image/webp"
                          aria-label={slot.label}
                          disabled={logoBusy !== null}
                          onChange={(e) => {
                            const file = e.target.files?.[0];
                            if (file) {
                              handleUploadLogo(slot.variant, file);
                            }
                            e.target.value = "";
                          }}
                          className="sr-only"
                        />
                      </label>
                      {slot.path && (
                        <button
                          type="button"
                          disabled={logoBusy !== null}
                          onClick={() => void handleDeleteLogo(slot.variant)}
                          aria-label={`Remove ${slot.label}`}
                          className="inline-flex items-center gap-1 rounded-lg border border-rose-200 bg-rose-50 px-2 py-1 text-[11px] font-medium text-rose-700 hover:bg-rose-100"
                        >
                          <Trash2 className="h-3 w-3" />
                          Remove
                        </button>
                      )}
                    </div>
                  </div>
                ))}
              </div>

              <label className="flex items-center gap-2 text-xs text-slate-700">
                <input
                  type="checkbox"
                  checked={draft.logo_has_wordmark}
                  onChange={(e) =>
                    setDraft({ ...draft, logo_has_wordmark: e.target.checked })
                  }
                  className="rounded border-slate-300"
                />
                Logo already includes company name (omit duplicate brand text on covers)
              </label>
            </div>

            <div className="space-y-2 pt-1 text-xs">
              {(
                [
                  ["auto_keywords_enabled", "Auto-refill monthly keyword calendar"],
                  ["auto_publish_enabled", "Auto-publish completed articles to default CMS"],
                  ["toc_enabled", "Include Table of Contents"],
                  ["cta_enabled", "Include contextual product CTA block"],
                  ["infographics_enabled", "Generate inline 2x SVG Data Infographics"],
                  ["video_enabled", "Embed relevant YouTube video"],
                  ["first_person_enabled", "Write in first-person plural ('we')"],
                  ["mention_similar_products", "Allow neutral comparison mentions"],
                  ["emojis_enabled", "Allow body emojis (never in headings)"],
                ] as const
              ).map(([field, label]) => (
                <label
                  key={field}
                  className="flex items-center justify-between rounded-lg bg-slate-50 px-3 py-2"
                >
                  <span className="font-medium text-slate-700">{label}</span>
                  <input
                    type="checkbox"
                    checked={Boolean(draft[field])}
                    onChange={(e) =>
                      setDraft({ ...draft, [field]: e.target.checked })
                    }
                    className="rounded border-slate-300 text-[#4a3fd6]"
                  />
                </label>
              ))}
            </div>

            <div className="border-t border-slate-100 pt-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div>
                  <h3 className="text-xs font-semibold text-slate-900">
                    Website Brand Visual System (<code className="font-mono">DESIGN.md</code>)
                  </h3>
                  <p className="text-[11px] text-slate-500">
                    Crawls your live site CSS tokens so every blog cover, workflow diagram, and chart matches your website design.
                  </p>
                </div>
                <button
                  type="button"
                  disabled={syncingDesign}
                  onClick={() => void handleExtractDesignMd()}
                  className="inline-flex items-center gap-1.5 rounded-lg bg-[#4a3fd6] px-3 py-1.5 text-xs font-medium text-white hover:bg-[#3d33b8] disabled:opacity-50"
                >
                  <RefreshCw
                    className={`h-3.5 w-3.5 ${syncingDesign ? "animate-spin" : ""}`}
                  />
                  {syncingDesign
                    ? "Extracting DESIGN.md..."
                    : "Extract DESIGN.md from Website"}
                </button>
              </div>

              <textarea
                rows={8}
                aria-label="Website DESIGN.md Specification"
                value={draft.design_md ?? ""}
                onChange={(e) =>
                  setDraft({ ...draft, design_md: e.target.value })
                }
                placeholder="Click 'Extract DESIGN.md from Website' to crawl your live CSS tokens, typography, and illustration schema into an editable DESIGN.md specification."
                className="mt-2.5 w-full rounded-lg border border-slate-300 bg-slate-50 p-2.5 font-mono text-[11px] leading-relaxed text-slate-800 focus:border-[#4a3fd6] focus:bg-white focus:outline-none"
              />
            </div>
          </div>
        </div>
      )}

      {tab === "links" && (
        <div className="space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3 rounded-xl border border-slate-200 bg-white p-4 shadow-xs">
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                Sitemap &amp; Portfolio Link Targets ({links.length})
              </h2>
              <p className="text-xs text-slate-500">
                Starred priority URLs are injected first during Stage 3 internal linking.
              </p>
            </div>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => void handleSyncSitemaps(false)}
                className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
              >
                <RefreshCw className="h-3.5 w-3.5" />
                Sync Product Sitemap
              </button>
              <button
                type="button"
                onClick={() => void handleSyncSitemaps(true)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[#4a3fd6] px-3 py-1.5 text-xs font-medium text-white hover:bg-[#3d33b8]"
              >
                <Globe className="h-3.5 w-3.5" />
                Sync Portfolio Sitemaps
              </button>
            </div>
          </div>

          <form
            onSubmit={handleAddManualLink}
            className="grid grid-cols-1 gap-2.5 rounded-xl border border-slate-200 bg-white p-4 shadow-xs md:grid-cols-4"
          >
            <input
              type="url"
              required
              value={manualUrl}
              onChange={(e) => setManualUrl(e.target.value)}
              placeholder="https://example.com/docs/quickstart"
              className="rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
            />
            <input
              type="text"
              value={manualTitle}
              onChange={(e) => setManualTitle(e.target.value)}
              placeholder="Target Page Title"
              className="rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
            />
            <input
              type="text"
              value={manualAnchors}
              onChange={(e) => setManualAnchors(e.target.value)}
              placeholder="Suggested anchors (comma-separated)"
              className="rounded-lg border border-slate-300 px-3 py-1.5 text-xs"
            />
            <button
              type="submit"
              className="rounded-lg bg-[#4a3fd6] px-3 py-1.5 text-xs font-medium text-white hover:bg-[#3d33b8]"
            >
              + Add Priority Link Target
            </button>
          </form>

          <div className="divide-y divide-slate-100 rounded-xl border border-slate-200 bg-white shadow-xs">
            {links.map((lnk) => (
              <div
                key={lnk.id}
                className="flex items-center justify-between gap-3 px-4 py-3 text-xs"
              >
                <div className="flex min-w-0 items-center gap-3">
                  <button
                    type="button"
                    aria-label={`Toggle priority for ${lnk.title}`}
                    onClick={async () => {
                      setErrorMessage(null);
                      try {
                        await ipc.toggleLinkTargetPriority(
                          lnk.id,
                          !lnk.is_prioritized
                        );
                        await loadRelations();
                      } catch (err) {
                        setErrorMessage(formatError(err));
                      }
                    }}
                    className={
                      lnk.is_prioritized
                        ? "text-amber-500"
                        : "text-slate-300 hover:text-amber-400"
                    }
                  >
                    <Star className="h-4 w-4 fill-current" />
                  </button>
                  <div className="min-w-0">
                    <div className="flex items-center gap-1.5 font-medium text-slate-900">
                      <Link2 className="h-3.5 w-3.5 text-slate-400" />
                      <span className="truncate">{lnk.title}</span>
                    </div>
                    <div className="truncate text-[11px] text-slate-500">
                      {lnk.url} · Anchors: {lnk.anchor_texts_json}
                    </div>
                  </div>
                </div>
                <button
                  type="button"
                  onClick={async () => {
                    setErrorMessage(null);
                    try {
                      await ipc.deleteLinkTarget(lnk.id);
                      await loadRelations();
                    } catch (err) {
                      setErrorMessage(formatError(err));
                    }
                  }}
                  className="text-slate-400 hover:text-rose-600"
                >
                  <Trash2 className="h-3.5 w-3.5" />
                </button>
              </div>
            ))}
          </div>
        </div>
      )}

      {tab === "gsc" && (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
          <form
            onSubmit={handleSaveGsc}
            className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs"
          >
            <h2 className="text-sm font-semibold text-slate-900">
              Google Search Console Connection
            </h2>
            <div>
              <label className="block text-xs font-medium text-slate-700">
                GSC Property (`sc-domain:...` or `https://...`)
              </label>
              <input
                type="text"
                required
                value={gscProp}
                onChange={(e) => setGscProp(e.target.value)}
                className="mt-1 w-full rounded-lg border border-slate-300 px-3 py-2 font-mono text-xs"
              />
            </div>
            <div>
              <label
                htmlFor="gsc-auth-mode"
                className="block text-xs font-medium text-slate-700"
              >
                Auth Mode
              </label>
              <select
                id="gsc-auth-mode"
                value={gscMode}
                onChange={(e) => setGscMode(e.target.value as GscAuthMode)}
                className="ow-select mt-1"
              >
                <option value="service_account">
                  Google Service Account JSON (Recommended)
                </option>
                <option value="oauth">
                  Google OAuth 2.0 Refresh Token
                </option>
                <option value="composio">
                  Composio CLI (Optional)
                </option>
              </select>
            </div>
            <div>
              <label
                htmlFor="gsc-account-email"
                className="block text-xs font-medium text-slate-700"
              >
                Account Email (Optional)
              </label>
              <input
                id="gsc-account-email"
                type="email"
                value={gscEmail}
                onChange={(e) => setGscEmail(e.target.value)}
                placeholder="owner@example.com"
                className="ow-input mt-1"
              />
            </div>
            {gscMode === "service_account" ? (
              <div className="space-y-2">
                <div className="rounded-lg border border-indigo-100 bg-indigo-50/70 px-3 py-2.5 text-[11px] leading-relaxed text-indigo-950">
                  <div className="font-semibold">
                    Direct Google Search Console API Setup
                  </div>
                  <ol className="mt-1 list-decimal space-y-0.5 pl-4">
                    <li>
                      Enable the Google Search Console API in Google Cloud
                      Console and create a Service Account JSON key.
                    </li>
                    <li>
                      Add the Service Account <code className="font-mono">client_email</code>{" "}
                      as a Restricted user in Google Search Console.
                    </li>
                    <li>
                      Paste the downloaded JSON key below (encrypted locally in Vault).
                    </li>
                  </ol>
                </div>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    Service Account Credentials JSON
                  </label>
                  <textarea
                    rows={4}
                    value={gscCredsJson}
                    onChange={(e) => setGscCredsJson(e.target.value)}
                    placeholder='{"type":"service_account","client_email":"...","private_key":"..."}'
                    className="ow-textarea mt-1 font-mono text-xs"
                  />
                </div>
              </div>
            ) : gscMode === "oauth" ? (
              <div className="space-y-2">
                <p className="rounded-lg border border-slate-200 bg-slate-50 px-3 py-2 text-[11px] text-slate-700">
                  Paste OAuth 2.0 JSON with <code className="font-mono">client_id</code>,{" "}
                  <code className="font-mono">client_secret</code>, and{" "}
                  <code className="font-mono">refresh_token</code> (scope:{" "}
                  <code className="font-mono">webmasters.readonly</code>).
                </p>
                <div>
                  <label className="block text-xs font-medium text-slate-700">
                    OAuth Credentials JSON (Encrypted in Vault)
                  </label>
                  <textarea
                    rows={4}
                    value={gscCredsJson}
                    onChange={(e) => setGscCredsJson(e.target.value)}
                    placeholder='{"client_id":"...","client_secret":"...","refresh_token":"..."}'
                    className="ow-textarea mt-1 font-mono text-xs"
                  />
                </div>
              </div>
            ) : (
              <p className="rounded-lg border border-indigo-100 bg-indigo-50/70 px-3 py-2.5 text-[11px] text-indigo-900">
                Optional: delegates Search Analytics queries to a locally authenticated{" "}
                <code className="font-mono">composio</code> CLI (<code className="font-mono">google_search_console</code> toolkit) with no credential file required.
              </p>
            )}
            <div className="flex flex-wrap items-center gap-2">
              <button
                type="submit"
                className="ow-btn-primary"
              >
                Save GSC Connection
              </button>
              {gsc && (
                <button
                  type="button"
                  disabled={syncingGsc}
                  onClick={() => void handleSyncGscNow()}
                  className="ow-btn-secondary"
                >
                  {syncingGsc ? "Syncing 28d GSC..." : "Sync 28d GSC Now"}
                </button>
              )}
              {gsc?.last_synced_at && (
                <span className="text-[11px] text-slate-500">
                  Last synced: {new Date(gsc.last_synced_at).toLocaleString()}
                </span>
              )}
            </div>
          </form>

          <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              Blog Path Prefix Filter
            </h2>
            <p className="text-xs text-slate-500">
              Only GSC URLs matching these prefixes are eligible for Article Improvements (protecting landing &amp; docs pages).
            </p>
            <input
              type="text"
              value={draft.blog_path_prefixes_json}
              onChange={(e) =>
                setDraft({
                  ...draft,
                  blog_path_prefixes_json: e.target.value,
                })
              }
              className="ow-input font-mono text-xs"
            />
          </div>
        </div>
      )}

      {tab === "storage" && (
        <div className="grid grid-cols-1 gap-6 lg:grid-cols-2">
          <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              S3 / Cloudflare R2 Public HTTPS Asset Store
            </h2>
            <p className="text-xs text-slate-500">
              Uploads 2x WebP covers &amp; infographics to a public HTTPS bucket so remote webhook receivers can fetch{" "}
              <code className="font-mono">image_url</code> assets cleanly.
            </p>
            <input
              type="url"
              aria-label="S3 Endpoint URL"
              value={s3Endpoint}
              onChange={(e) => setS3Endpoint(e.target.value)}
              placeholder="S3/R2 Endpoint URL (https://...r2.cloudflarestorage.com)"
              className="ow-input"
            />
            <div className="grid grid-cols-2 gap-2.5">
              <input
                type="text"
                aria-label="S3 Bucket Name"
                value={s3Bucket}
                onChange={(e) => setS3Bucket(e.target.value)}
                placeholder="Bucket Name"
                className="ow-input"
              />
              <input
                type="text"
                aria-label="S3 Region"
                value={s3Region}
                onChange={(e) => setS3Region(e.target.value)}
                placeholder="Region (auto)"
                className="ow-input"
              />
            </div>
            <input
              type="url"
              aria-label="S3 Public HTTPS Base URL"
              value={s3PublicBase}
              onChange={(e) => setS3PublicBase(e.target.value)}
              placeholder="Public HTTPS Base URL (https://assets.example.com/blog)"
              className="ow-input"
            />
            <input
              type="text"
              aria-label="S3 Object Key Prefix"
              value={s3Prefix}
              onChange={(e) => setS3Prefix(e.target.value)}
              placeholder="Object Key Prefix (optional)"
              className="w-full rounded-lg border border-slate-300 px-3 py-2 text-xs"
            />
            <div className="space-y-2 border-t border-slate-100 pt-2.5">
              <div className="flex items-center justify-between text-[11px]">
                <span className="font-medium text-slate-700">
                  S3 / R2 Credentials (Encrypted in Vault)
                </span>
                {existingS3SecretRef && (
                  <span className="rounded-full bg-emerald-50 px-2 py-0.5 font-mono text-[10px] font-semibold text-emerald-700">
                    Vault: {existingS3SecretRef}
                  </span>
                )}
              </div>
              <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                <input
                  type="text"
                  aria-label="S3 Access Key ID"
                  value={s3AccessKeyId}
                  onChange={(e) => setS3AccessKeyId(e.target.value)}
                  placeholder={
                    existingS3SecretRef
                      ? "Access Key ID (blank keeps Vault key)"
                      : "S3 Access Key ID"
                  }
                  className="rounded-lg border border-slate-300 px-3 py-2 text-xs"
                />
                <input
                  type="password"
                  aria-label="S3 Secret Access Key"
                  value={s3SecretAccessKey}
                  onChange={(e) => setS3SecretAccessKey(e.target.value)}
                  placeholder={
                    existingS3SecretRef
                      ? "Secret Key (blank keeps Vault secret)"
                      : "S3 Secret Access Key"
                  }
                  className="rounded-lg border border-slate-300 px-3 py-2 text-xs"
                />
              </div>
            </div>
          </div>

          <div className="space-y-3 rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
            <h2 className="text-sm font-semibold text-slate-900">
              Multi-Machine Workspace Sync (`.outwriter.json`)
            </h2>
            <p className="text-xs text-slate-500">
              UUIDv7 + timestamp entity-level merge without overwriting newer edits or enabling background cron on secondary machines.
            </p>
            <div className="flex gap-2">
              <button
                type="button"
                onClick={() => void handleExportBundle()}
                className="inline-flex items-center gap-1.5 rounded-lg border border-slate-300 px-3 py-1.5 text-xs font-medium text-slate-700 hover:bg-slate-50"
              >
                <Download className="h-3.5 w-3.5" />
                Export Workspace JSON
              </button>
              <button
                type="button"
                onClick={() => void handleImportBundle()}
                className="inline-flex items-center gap-1.5 rounded-lg bg-[#4a3fd6] px-3 py-1.5 text-xs font-medium text-white hover:bg-[#3d33b8]"
              >
                <Upload className="h-3.5 w-3.5" />
                Import &amp; Merge JSON
              </button>
            </div>
            <textarea
              rows={8}
              value={bundleJsonText}
              onChange={(e) => setBundleJsonText(e.target.value)}
              placeholder="Click Export Workspace JSON or paste a .outwriter.json bundle here to merge..."
              className="w-full rounded-lg border border-slate-300 p-2.5 font-mono text-[11px]"
            />
          </div>
        </div>
      )}
    </div>
  );
}
