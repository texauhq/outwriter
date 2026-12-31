import React, {
  Component,
  useCallback,
  useEffect,
  useRef,
  useState,
} from "react";
import {
  Activity,
  AlertTriangle,
  BookOpen,
  Calendar,
  Download,
  FileText,
  Home,
  Layers,
  LayoutGrid,
  MessageSquareQuote,
  Plus,
  Settings,
  Sparkles,
  Wrench,
  X,
} from "lucide-react";
import {
  AppUpdateInfo,
  Article,
  MachineSettings,
  Product,
  ProviderHealth,
  formatError,
  ipc,
  parseMachineModelConfig,
  subscribeDesktopEvent,
} from "./lib/ipc";
import { normalizeWebsiteUrl } from "./lib/url";
import ArticleEditorView from "./views/ArticleEditorView";
import ArticlesView from "./views/ArticlesView";
import CitationsView from "./views/CitationsView";
import HomeView from "./views/HomeView";
import ImprovementsView from "./views/ImprovementsView";
import IntegrationsDoctorView from "./views/IntegrationsDoctorView";
import KnowledgeView from "./views/KnowledgeView";
import OnboardingWizard from "./views/OnboardingWizard";
import PlannerView from "./views/PlannerView";
import ScalablePagesView from "./views/ScalablePagesView";
import SettingsView, { SettingsTab } from "./views/SettingsView";
import BusinessFactsReviewModal from "./components/BusinessFactsReviewModal";

export type NavView =
  | "home"
  | "knowledge"
  | "planner"
  | "scalable"
  | "improvements"
  | "articles"
  | "editor"
  | "citations"
  | "settings"
  | "integrations";

function makeBlankProduct(name: string, websiteUrl: string): Product {
  const now = new Date().toISOString();
  return {
    id: "",
    name: name.trim(),
    website_url: websiteUrl.trim(),
    blog_path_prefixes_json: '["/blog/"]',
    language: "en",
    country: "US",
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

interface ViewErrorBoundaryProps {
  resetKey: string;
  children: React.ReactNode;
}

interface ViewErrorBoundaryState {
  error: Error | null;
}

class ViewErrorBoundary extends Component<
  ViewErrorBoundaryProps,
  ViewErrorBoundaryState
> {
  state: ViewErrorBoundaryState = { error: null };

  static getDerivedStateFromError(error: Error): ViewErrorBoundaryState {
    return { error };
  }

  componentDidUpdate(prevProps: ViewErrorBoundaryProps) {
    if (prevProps.resetKey !== this.props.resetKey && this.state.error) {
      this.setState({ error: null });
    }
  }

  render() {
    if (this.state.error) {
      return (
        <div className="mx-auto mt-16 max-w-lg rounded-2xl border border-rose-200 bg-white p-6 shadow-xs">
          <h2 className="text-base font-semibold text-rose-900">
            Something went wrong rendering this view
          </h2>
          <p className="mt-1.5 font-mono text-xs text-rose-700">
            {this.state.error.message}
          </p>
          <button
            type="button"
            onClick={() => this.setState({ error: null })}
            className="ow-btn-primary mt-4"
          >
            Reload View
          </button>
        </div>
      );
    }
    return this.props.children;
  }
}

export default function App(): React.ReactElement {
  const [products, setProducts] = useState<Product[]>([]);
  const [activeProductId, setActiveProductId] = useState<string>("");
  const [activeView, setActiveView] = useState<NavView>("home");
  const [settingsInitialTab, setSettingsInitialTab] =
    useState<SettingsTab>("business");
  const [editingArticleId, setEditingArticleId] = useState<string | null>(null);
  const [machineSettings, setMachineSettings] =
    useState<MachineSettings | null>(null);
  const [providers, setProviders] = useState<ProviderHealth[]>([]);
  const [loading, setLoading] = useState<boolean>(true);
  const [inOnboarding, setInOnboarding] = useState<boolean>(false);
  const [shellError, setShellError] = useState<string | null>(null);
  const [availableUpdate, setAvailableUpdate] = useState<AppUpdateInfo | null>(
    null
  );
  const [updateDismissed, setUpdateDismissed] = useState<boolean>(false);
  const [installingUpdate, setInstallingUpdate] = useState<boolean>(false);

  const [showAddProduct, setShowAddProduct] = useState<boolean>(false);
  const [newProdName, setNewProdName] = useState<string>("");
  const [newProdUrl, setNewProdUrl] = useState<string>("");
  const [modalError, setModalError] = useState<string | null>(null);
  const [creatingProd, setCreatingProd] = useState<boolean>(false);

  const [blockedArticles, setBlockedArticles] = useState<Article[]>([]);
  const [showBlockedModal, setShowBlockedModal] = useState<boolean>(false);
  const seenBlockedIdsRef = useRef<Set<string>>(new Set());

  const loadWorkspaceShell = useCallback(async () => {
    setLoading(true);
    setShellError(null);
    try {
      const [prods, settings, health] = await Promise.all([
        ipc.listProducts(),
        ipc.getMachineSettings(),
        ipc.getProviderHealth(false),
      ]);
      setProducts(prods);
      setMachineSettings(settings);
      setProviders(health);
      if (prods.length === 0) {
        setInOnboarding(true);
      }
      setActiveProductId((prev) => {
        if (prev && prods.some((p) => p.id === prev)) return prev;
        return prods[0]?.id ?? "";
      });
    } catch (err) {
      setShellError(formatError(err));
    } finally {
      setLoading(false);
    }
  }, []);

  useEffect(() => {
    void loadWorkspaceShell();
  }, [loadWorkspaceShell]);

  useEffect(() => {
    let active = true;
    void ipc
      .checkForAppUpdate()
      .then((info) => {
        if (active && info.available) {
          setAvailableUpdate(info);
        }
      })
      .catch(() => {
        // Ignore silent startup update-check failures when offline
      });
    return () => {
      active = false;
    };
  }, []);

  useEffect(() => {
    if (!showAddProduct) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setShowAddProduct(false);
        setModalError(null);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [showAddProduct]);

  useEffect(() => {
    let cleanupSettings: (() => void) | undefined;
    let cleanupTick: (() => void) | undefined;

    void subscribeDesktopEvent("machine-settings:updated", (updated) => {
      setMachineSettings(updated);
    }).then((fn) => {
      cleanupSettings = fn;
    });

    void subscribeDesktopEvent("scheduler:tick", (summary) => {
      setMachineSettings((prev) =>
        prev ? { ...prev, scheduler_enabled: summary.scheduler_enabled } : prev
      );
    }).then((fn) => {
      cleanupTick = fn;
    });

    return () => {
      cleanupSettings?.();
      cleanupTick?.();
    };
  }, []);

  const activeProduct =
    products.find((p) => p.id === activeProductId) ?? products[0] ?? null;

  const refreshBlockedArticles = useCallback(
    async (productId: string, openOnNew: boolean) => {
      try {
        const list = await ipc.listArticles(productId);
        const blocked = list.filter((art) => {
          if (art.force_published || art.status === "published") return false;
          try {
            const parsed = JSON.parse(art.fact_audit_json) as {
              passed?: boolean;
            };
            return parsed.passed === false;
          } catch {
            return true;
          }
        });
        setBlockedArticles(blocked);
        if (openOnNew && blocked.length > 0) {
          const hasUnseen = blocked.some(
            (art) => !seenBlockedIdsRef.current.has(art.id)
          );
          if (hasUnseen) {
            blocked.forEach((art) => seenBlockedIdsRef.current.add(art.id));
            setShowBlockedModal(true);
          }
        }
      } catch {
        // Non-fatal: workspace views handle their own errors
      }
    },
    []
  );

  useEffect(() => {
    seenBlockedIdsRef.current.clear();
    if (!activeProduct?.id) {
      setBlockedArticles([]);
      return;
    }
    void refreshBlockedArticles(activeProduct.id, true);
  }, [activeProduct?.id, refreshBlockedArticles]);

  useEffect(() => {
    let cleanupTick: (() => void) | undefined;
    void subscribeDesktopEvent("scheduler:tick", (summary) => {
      if (!activeProduct?.id) return;
      const hasBlocked =
        (summary.blocked_article_ids?.length ?? 0) > 0 ||
        summary.articles_generated > 0 ||
        summary.articles_published > 0;
      if (hasBlocked) {
        void refreshBlockedArticles(activeProduct.id, true);
      }
    }).then((fn) => {
      cleanupTick = fn;
    });
    return () => {
      cleanupTick?.();
    };
  }, [activeProduct?.id, refreshBlockedArticles]);

  const handleOpenArticle = (article: Article | string) => {
    const id = typeof article === "string" ? article : article.id;
    setEditingArticleId(id);
    setActiveView("editor");
  };

  const handleProductUpdated = (saved: Product) => {
    setProducts((prev) =>
      prev.some((p) => p.id === saved.id)
        ? prev.map((p) => (p.id === saved.id ? saved : p))
        : [...prev, saved]
    );
    setActiveProductId(saved.id);
  };

  const handleNavigate = (view: NavView, settingsTab?: SettingsTab) => {
    if (settingsTab) {
      setSettingsInitialTab(settingsTab);
    }
    setActiveView(view);
  };

  const handleCreateProduct = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!newProdName.trim()) {
      setModalError("Enter a product name.");
      return;
    }
    const normalized = normalizeWebsiteUrl(newProdUrl);
    if (!normalized.ok) {
      setModalError(normalized.error);
      return;
    }
    setModalError(null);
    setShellError(null);
    setCreatingProd(true);
    try {
      const created = await ipc.upsertProduct(
        makeBlankProduct(newProdName, normalized.url)
      );
      handleProductUpdated(created);
      setInOnboarding(false);
      setNewProdName("");
      setNewProdUrl("");
      setShowAddProduct(false);
    } catch (err) {
      setModalError(formatError(err));
    } finally {
      setCreatingProd(false);
    }
  };

  const hasProbedReadiness = providers.some(
    (p) => p.ready || (p.available && p.error !== null)
  );
  const cliStatusSummary = hasProbedReadiness
    ? `${providers.filter((p) => p.ready).length}/3 ready`
    : `${providers.filter((p) => p.available).length}/3 installed`;
  const parsedModelConfig = parseMachineModelConfig(
    machineSettings?.model_config_json
  );
  const activeLocalModelLabel =
    parsedModelConfig.local_model.enabled &&
    parsedModelConfig.local_model.model.trim()
      ? parsedModelConfig.local_model.model.trim()
      : null;

  const navItems: { id: NavView; label: string; icon: React.ReactNode }[] = [
    { id: "home", label: "Home", icon: <Home className="h-4 w-4" /> },
    {
      id: "knowledge",
      label: "Business Knowledge",
      icon: <BookOpen className="h-4 w-4" />,
    },
    {
      id: "planner",
      label: "Content Planner",
      icon: <Calendar className="h-4 w-4" />,
    },
    {
      id: "scalable",
      label: "Scalable Landing Pages",
      icon: <LayoutGrid className="h-4 w-4" />,
    },
    {
      id: "improvements",
      label: "Improvements",
      icon: <Sparkles className="h-4 w-4" />
    },
    {
      id: "articles",
      label: "Content History",
      icon: <FileText className="h-4 w-4" />,
    },
    {
      id: "citations",
      label: "AI Citations",
      icon: <MessageSquareQuote className="h-4 w-4" />,
    },
    {
      id: "settings",
      label: "Articles & Settings",
      icon: <Settings className="h-4 w-4" />,
    },
    {
      id: "integrations",
      label: "Integrations & Doctor",
      icon: <Wrench className="h-4 w-4" />,
    },
  ];

  return (
    <div className="flex h-screen w-screen overflow-hidden bg-slate-50 text-slate-900">
      {/* Native Desktop Sidebar */}
      <aside className="flex w-[272px] shrink-0 flex-col border-r border-slate-200 bg-white">
        <div className="flex items-center gap-2.5 border-b border-slate-100 px-4 py-3.5">
          <div className="flex h-8 w-8 items-center justify-center rounded-lg bg-[#4a3fd6] text-white shadow-xs">
            <Layers className="h-4 w-4" />
          </div>
          <div>
            <div className="text-sm font-semibold tracking-tight text-slate-900">
              OutWriter
            </div>
            <div className="text-[11px] text-slate-500">
              Local SEO & Content Engine
            </div>
          </div>
        </div>

        {/* Multi-Product Switcher */}
        <div className="border-b border-slate-100 p-3">
          <div className="mb-1.5 flex items-center justify-between gap-2">
            <label
              htmlFor="product-workspace-switcher"
              className="whitespace-nowrap text-[11px] font-medium uppercase tracking-wider text-slate-400"
            >
              Workspace
            </label>
            <button
              type="button"
              aria-label="Add Product"
              onClick={() => {
                setModalError(null);
                setShowAddProduct(true);
              }}
              className="inline-flex shrink-0 items-center gap-1 whitespace-nowrap rounded px-1.5 py-0.5 text-[11px] font-medium text-[#4a3fd6] hover:bg-[#4a3fd6]/10"
            >
              <Plus className="h-3 w-3" />
              Add
            </button>
          </div>
          {products.length > 0 ? (
            <select
              id="product-workspace-switcher"
              aria-label="Active Product Workspace"
              value={activeProduct?.id ?? ""}
              onChange={(e) => {
                setActiveProductId(e.target.value);
                if (activeView === "editor") {
                  setActiveView("articles");
                  setEditingArticleId(null);
                }
              }}
              className="ow-select bg-slate-50 font-medium"
            >
              {products.map((prod) => (
                <option key={prod.id} value={prod.id}>
                  {prod.name} ({prod.website_url.replace(/^https?:\/\//, "")})
                </option>
              ))}
            </select>
          ) : (
            <div className="rounded-lg border border-dashed border-slate-200 px-2.5 py-2 text-xs text-slate-500">
              No workspace yet
            </div>
          )}
        </div>

        {/* Navigation Links */}
        <nav className="flex-1 space-y-0.5 overflow-y-auto p-2.5">
          {navItems.map((item) => {
            const requiresProduct =
              item.id !== "home" && item.id !== "integrations";
            const isDisabled = !activeProduct && requiresProduct;
            const isSelected =
              activeView === item.id ||
              (item.id === "articles" && activeView === "editor");
            return (
              <button
                key={item.id}
                type="button"
                disabled={isDisabled}
                title={
                  isDisabled ? "Create a product workspace first" : undefined
                }
                onClick={() => setActiveView(item.id)}
                className={`flex w-full items-center gap-2.5 rounded-lg px-3 py-2 text-left text-sm font-medium transition-colors ${
                  isSelected
                    ? "bg-[#4a3fd6]/10 text-[#4a3fd6]"
                    : isDisabled
                      ? "text-slate-400 opacity-55"
                      : "text-slate-600 hover:bg-slate-100 hover:text-slate-900"
                }`}
              >
                <span
                  className={isSelected ? "text-[#4a3fd6]" : "text-slate-400"}
                >
                  {item.icon}
                </span>
                {item.label}
              </button>
            );
          })}
        </nav>

        {/* System Tray & Local CLI Runtime Footer */}
        <div className="border-t border-slate-200 bg-slate-50/70 p-3 text-xs">
          {blockedArticles.length > 0 && (
            <button
              type="button"
              onClick={() => setShowBlockedModal(true)}
              className="mb-2.5 flex w-full items-center justify-between gap-2 rounded-lg border border-amber-300 bg-amber-50 px-2.5 py-1.5 text-left text-[11px] font-semibold text-amber-900 hover:bg-amber-100"
            >
              <span className="flex items-center gap-1.5">
                <AlertTriangle className="h-3.5 w-3.5 shrink-0 text-amber-700" />
                {blockedArticles.length} Blocked &mdash; Review
              </span>
              <span className="text-[10px] underline">Open</span>
            </button>
          )}
          <div className="flex items-center justify-between">
            <span className="flex items-center gap-1.5 font-medium text-slate-700">
              <Activity className="h-3.5 w-3.5 text-[#4a3fd6]" />
              Background Cron
            </span>
            <span
              className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[11px] font-medium ${
                machineSettings?.scheduler_enabled
                  ? "bg-emerald-100 text-emerald-800"
                  : "bg-slate-200 text-slate-700"
              }`}
            >
              <span
                className={`h-1.5 w-1.5 rounded-full ${
                  machineSettings?.scheduler_enabled
                    ? "bg-emerald-500"
                    : "bg-slate-400"
                }`}
              />
              {machineSettings?.scheduler_enabled ? "Active" : "Paused"}
            </span>
          </div>
          <div className="mt-1.5 flex items-center justify-between text-[11px] text-slate-500">
            <span>Local Subscription CLIs</span>
            <button
              type="button"
              onClick={() => setActiveView("integrations")}
              className="font-medium text-[#4a3fd6] hover:underline"
            >
              {cliStatusSummary}
            </button>
          </div>
          {activeLocalModelLabel && (
            <div className="mt-1 flex items-center justify-between gap-2 text-[11px] text-slate-500">
              <span>Local Model</span>
              <span className="truncate font-mono font-medium text-slate-700">
                {activeLocalModelLabel}
              </span>
            </div>
          )}
        </div>
      </aside>

      {/* Main Content Area */}
      <main className="flex-1 overflow-y-auto">
        {availableUpdate?.available && !updateDismissed && (
          <div className="mx-6 mt-4 flex flex-wrap items-center justify-between gap-3 rounded-lg border border-indigo-200 bg-indigo-50 px-4 py-2.5 text-xs text-indigo-950">
            <div className="flex items-center gap-2 font-medium">
              <Download className="h-3.5 w-3.5 text-[#4a3fd6]" />
              <span>
                OutWriter v{availableUpdate.version} is available (current v
                {availableUpdate.current_version}).
              </span>
            </div>
            <div className="flex items-center gap-2">
              <button
                type="button"
                disabled={installingUpdate}
                onClick={async () => {
                  setShellError(null);
                  setInstallingUpdate(true);
                  try {
                    await ipc.installAppUpdate();
                  } catch (err) {
                    setShellError(formatError(err));
                    setInstallingUpdate(false);
                  }
                }}
                className="ow-btn-primary"
              >
                {installingUpdate ? "Installing..." : "Install & Restart"}
              </button>
              <button
                type="button"
                aria-label="Dismiss update banner"
                onClick={() => setUpdateDismissed(true)}
                className="ow-btn-icon text-indigo-700 hover:bg-indigo-100"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        )}
        {shellError && (
          <div
            role="alert"
            className="mx-6 mt-4 rounded-lg border border-rose-200 bg-rose-50 px-4 py-2.5 text-xs font-medium text-rose-900"
          >
            {shellError}
          </div>
        )}
        {loading ? (
          <div className="flex h-full items-center justify-center text-sm text-slate-500">
            Loading OutWriter workspace...
          </div>
        ) : (
          <ViewErrorBoundary
            resetKey={`${activeView}:${activeProduct?.id ?? "none"}:${inOnboarding}`}
          >
            {activeView === "integrations" ? (
              <IntegrationsDoctorView
                product={activeProduct}
                machineSettings={machineSettings}
                providers={providers}
                onMachineSettingsChanged={setMachineSettings}
                onProvidersRefreshed={setProviders}
              />
            ) : !activeProduct || inOnboarding ? (
              <OnboardingWizard
                providers={providers}
                machineSettings={machineSettings}
                onProvidersRefreshed={setProviders}
                onMachineSettingsChanged={setMachineSettings}
                onProductCreated={handleProductUpdated}
                onComplete={(nav) => {
                  setInOnboarding(false);
                  if (nav) setActiveView(nav);
                }}
                onOpenDoctor={() => setActiveView("integrations")}
              />
            ) : (
              <>
                {activeView === "home" && (
                  <HomeView
                    product={activeProduct}
                    providers={providers}
                    hasLocalModel={Boolean(activeLocalModelLabel)}
                    onNavigate={handleNavigate}
                    onOpenArticle={handleOpenArticle}
                  />
                )}
                {activeView === "knowledge" && (
                  <KnowledgeView product={activeProduct} />
                )}
                {activeView === "planner" && (
                  <PlannerView
                    product={activeProduct}
                    onOpenArticle={handleOpenArticle}
                  />
                )}
                {activeView === "scalable" && (
                  <ScalablePagesView
                    product={activeProduct}
                    onOpenArticle={handleOpenArticle}
                    onProductUpdated={handleProductUpdated}
                    onNavigate={handleNavigate}
                  />
                )}
                {activeView === "improvements" && (
                  <ImprovementsView product={activeProduct} />
                )}
                {activeView === "articles" && (
                  <ArticlesView
                    product={activeProduct}
                    onOpenArticle={handleOpenArticle}
                  />
                )}
                {activeView === "editor" && editingArticleId && (
                  <ArticleEditorView
                    product={activeProduct}
                    articleId={editingArticleId}
                    onBack={() => setActiveView("articles")}
                  />
                )}
                {activeView === "citations" && (
                  <CitationsView product={activeProduct} />
                )}
                {activeView === "settings" && (
                  <SettingsView
                    product={activeProduct}
                    initialTab={settingsInitialTab}
                    onProductSaved={handleProductUpdated}
                  />
                )}
              </>
            )}
          </ViewErrorBoundary>
        )}
      </main>

      {/* Add Product Modal */}
      {showAddProduct && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Add Product Workspace"
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/40 p-4"
        >
          <form
            onSubmit={handleCreateProduct}
            className="w-full max-w-md rounded-xl border border-slate-200 bg-white p-6 shadow-xl"
          >
            <div className="flex items-start justify-between gap-2">
              <div>
                <h2 className="text-base font-semibold text-slate-900">
                  Add Product Workspace
                </h2>
                <p className="mt-1 text-xs text-slate-500">
                  {products.length === 0
                    ? "Set up your first company website in this local SQLite workspace."
                    : "Add another company website to this local SQLite workspace."}
                </p>
              </div>
              <button
                type="button"
                aria-label="Close modal"
                onClick={() => {
                  setShowAddProduct(false);
                  setModalError(null);
                }}
                className="ow-btn-icon -mt-1 -mr-1"
              >
                <X className="h-4 w-4" />
              </button>
            </div>
            {modalError && (
              <div
                role="alert"
                className="mt-3 rounded-lg border border-rose-200 bg-rose-50 px-3 py-2 text-xs font-medium text-rose-900"
              >
                {modalError}
              </div>
            )}
            <div className="mt-4 space-y-3">
              <div>
                <label
                  htmlFor="new-prod-name"
                  className="block text-xs font-medium text-slate-700"
                >
                  Product Name
                </label>
                <input
                  id="new-prod-name"
                  type="text"
                  autoFocus
                  required
                  value={newProdName}
                  onChange={(e) => setNewProdName(e.target.value)}
                  placeholder="e.g. Acme API"
                  className="ow-input mt-1"
                />
              </div>
              <div>
                <label
                  htmlFor="new-prod-url"
                  className="block text-xs font-medium text-slate-700"
                >
                  Website URL
                </label>
                <input
                  id="new-prod-url"
                  type="text"
                  inputMode="url"
                  required
                  value={newProdUrl}
                  onChange={(e) => setNewProdUrl(e.target.value)}
                  placeholder="https://example.com"
                  className="ow-input mt-1"
                />
              </div>
            </div>
            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => {
                  setShowAddProduct(false);
                  setModalError(null);
                }}
                className="ow-btn-secondary"
              >
                Cancel
              </button>
              <button
                type="submit"
                disabled={creatingProd}
                className="ow-btn-primary"
              >
                {creatingProd ? "Creating..." : "Create Workspace"}
              </button>
            </div>
          </form>
        </div>
      )}

      {activeProduct && (
        <BusinessFactsReviewModal
          open={showBlockedModal}
          productName={activeProduct.name}
          articles={blockedArticles}
          onClose={() => setShowBlockedModal(false)}
          onOpenEditor={(art) => {
            setShowBlockedModal(false);
            handleOpenArticle(art);
          }}
          onArticleUpdated={() => {
            void refreshBlockedArticles(activeProduct.id, false);
          }}
          onPublished={() => {
            void refreshBlockedArticles(activeProduct.id, false);
          }}
        />
      )}
    </div>
  );
}
