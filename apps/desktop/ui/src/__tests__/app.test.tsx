import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import App from "../App";
import {
  emitMockEvent,
  ipc,
  resetMockDesktopStore,
  stripOutwriterToolFences,
} from "../lib/ipc";
import {
  escapeHtml,
  htmlToMarkdown,
  markdownToHtml,
  normalizeCoverStyleId,
} from "../views/ArticleEditorView";
import { normalizeWebsiteUrl } from "../lib/url";
import { formatProviderDetail } from "../views/OnboardingWizard";

describe("OutWriter Desktop UI", () => {
  beforeEach(() => {
    resetMockDesktopStore();
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("switches between AcmeAPI and Northstar workspaces with zero SaaS bloat and opens all 7 pSEO Playbooks in Planner", async () => {
    const user = userEvent.setup();
    render(<App />);

    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // Zero SaaS bloat check: no login, billing, credit meters, or Publish & Earn
    expect(screen.queryByText(/Publish & Earn/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Upgrade Plan/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Credits Remaining/i)).not.toBeInTheDocument();

    // Switch active product workspace from AcmeAPI -> Northstar
    const switcher = screen.getByLabelText(/Active Product Workspace/i);
    await user.selectOptions(switcher, "prod-northstar");
    expect(await screen.findByText("Northstar")).toBeInTheDocument();

    // Switch back to AcmeAPI and open Content Planner -> pSEO Playbooks modal
    await user.selectOptions(switcher, "prod-acmeapi");
    await user.click(screen.getByRole("button", { name: /Content Planner/i }));
    await user.click(screen.getByRole("button", { name: /pSEO Playbooks/i }));

    // Verify all 7 recovered pSEO Playbooks render verbatim
    expect(await screen.findByText("Alternatives")).toBeInTheDocument();
    expect(screen.getByText("Vs / Comparison")).toBeInTheDocument();
    expect(screen.getByText("Best-of Listicles")).toBeInTheDocument();
    expect(screen.getByText("Use-case / Persona")).toBeInTheDocument();
    expect(screen.getByText("Integrations")).toBeInTheDocument();
    expect(screen.getByText("Cost & Pricing")).toBeInTheDocument();
    expect(screen.getByText("Glossary / What is")).toBeInTheDocument();
  });

  it("strips outwriter-tool JSON fences during live keyword chat streaming and reconciles with Done.assistant_message.content", async () => {
    // Unit-level guarantee on partial + complete fences
    expect(
      stripOutwriterToolFences(
        'Top alternatives keywords:\n\n```outwriter-tool\n{"tool":"discover_keywords","keywords":['
      )
    ).toBe("Top alternatives keywords:");
    expect(
      stripOutwriterToolFences(
        'Top alternatives keywords:\n```outwriter-tool\n{"tool":"discover_keywords"}\n```\nPick any to schedule.'
      )
    ).toBe("Top alternatives keywords:\n\nPick any to schedule.");

    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content Planner/i }));
    await user.click(screen.getByRole("button", { name: /Research Keywords/i }));

    const drawer = await screen.findByTestId("keyword-chat-drawer");

    // Simulate live streaming Token events containing raw ```outwriter-tool JSON
    act(() => {
      emitMockEvent("keyword-chat:event", {
        product_id: "prod-acmeapi",
        conversation_id: "conv-stream-1",
        event: {
          type: "token",
          data: 'Found 3 strong alternatives keywords for AcmeAPI.\n\n```outwriter-tool\n{"tool":"discover_keywords","keywords":[{"keyword":"clearbit alternatives"}]}',
        },
      });
    });

    expect(
      await within(drawer).findByText(/Found 3 strong alternatives keywords for AcmeAPI/i)
    ).toBeInTheDocument();
    expect(within(drawer).queryByText(/discover_keywords/i)).not.toBeInTheDocument();
    expect(within(drawer).queryByText(/outwriter-tool/i)).not.toBeInTheDocument();

    // Emit Done event and verify authoritative reconciliation (e.g. after CLI fallback)
    act(() => {
      emitMockEvent("keyword-chat:event", {
        product_id: "prod-acmeapi",
        conversation_id: "conv-stream-1",
        event: {
          type: "done",
          data: {
            conversation_id: "conv-stream-1",
            assistant_message: {
              id: "msg-done-1",
              conversation_id: "conv-stream-1",
              product_id: "prod-acmeapi",
              role: "assistant",
              content:
                "Reconciled response: ranked 3 high-opportunity alternatives keywords ready to schedule.",
              tool_payload_json: null,
              created_at: "2026-12-28T10:00:00Z",
              updated_at: "2026-12-28T10:00:00Z",
            },
            discovered_keywords: [],
            scheduled_keywords: [],
            skipped_schedule_count: 0,
            unscheduled_keywords: [],
            improvements: [],
          },
        },
      });
    });

    expect(
      await within(drawer).findByText(/Reconciled response: ranked 3 high-opportunity alternatives keywords/i)
    ).toBeInTheDocument();
  });

  it("filters and toggles 9-category Business Knowledge facts and adds new facts", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Business Knowledge/i }));

    // Verify category filter chips exist across all 9 categories
    expect(await screen.findByRole("button", { name: /Offer & Prices/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Credentials & Proof/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /How We Work/i })).toBeInTheDocument();

    const firstToggle = screen.getAllByRole("switch", { name: /Toggle fact/i })[0];
    expect(firstToggle).toHaveAttribute("aria-checked", "true");
    await user.click(firstToggle);
    await waitFor(() => {
      expect(firstToggle).toHaveAttribute("aria-checked", "false");
    });
  });

  it("renders Article Editor with TipTap + Markdown toggle, live 14-check SEO score panel, slop linter, and cover style switcher", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content History/i }));
    const openBtn = await screen.findByRole("button", {
      name: /Open Contact Enrichment API/i,
    });
    await user.click(openBtn);

    // Verify 14-check SEO Score panel renders all 14 checks
    const scorePanel = await screen.findByTestId("seo-score-panel");
    expect(within(scorePanel).getByText(/14-Check SEO Score/i)).toBeInTheDocument();
    const checkItems = within(scorePanel).getAllByTestId("seo-check-row");
    expect(checkItems).toHaveLength(14);

    // Switch to Raw Markdown mode and inject a banned slop word ("delve") -> live slop linter flags it
    await user.click(screen.getByRole("button", { name: /Raw Markdown/i }));
    const mdEditor = await screen.findByLabelText(/Raw Markdown Content/i);
    await user.type(mdEditor, "\n\nWe delve into enrichment metrics.");

    const slopPanel = await screen.findByTestId("slop-lint-panel");
    await waitFor(() => {
      expect(within(slopPanel).getAllByText(/delve/i).length).toBeGreaterThan(0);
    });

    // Cover style switcher shows all 4 deterministic SVG layouts
    expect(screen.getByRole("button", { name: "Signature" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Sketch" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Editorial Collage" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Blueprint" })).toBeInTheDocument();
  });

  it("reviews GSC Improvements side-by-side Markdown diff and approves update_article push, plus runs AI Citations and installs CLI in Provider Doctor", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // GSC Improvements diff & update_article push
    await user.click(screen.getByRole("button", { name: /Improvements/i }));
    expect(await screen.findByTestId("improvements-diff-panel")).toBeInTheDocument();

    const approveBtn = screen.getByRole("button", {
      name: /Approve & Push \(update_article\)/i,
    });
    await user.click(approveBtn);
    const pushedBadges = await screen.findAllByText(/approved_pushed/i);
    expect(pushedBadges.length).toBeGreaterThan(0);

    // AI Citations 3-engine run matrix & third-party listicles
    await user.click(screen.getByRole("button", { name: /AI Citations/i }));
    expect(await screen.findByText(/3-Engine AI Citations Monitor/i)).toBeInTheDocument();
    expect(screen.getAllByText(/g2\.com/i).length).toBeGreaterThan(0);

    // Product & Articles Settings -> Export .outwriter.json Workspace Bundle
    await user.click(screen.getByRole("button", { name: /Articles & Settings/i }));
    await user.click(
      await screen.findByRole("button", {
        name: /Asset Storage & Workspace Sync/i,
      })
    );
    await user.click(
      screen.getByRole("button", { name: /Export Workspace JSON/i })
    );
    expect(
      await screen.findByText(/Exported \.outwriter\.json workspace bundle/i)
    ).toBeInTheDocument();

    // Integrations & Provider Doctor -> Install outwriter CLI to PATH
    await user.click(screen.getByRole("button", { name: /Integrations & Doctor/i }));
    expect(
      (await screen.findAllByText(/Custom Bearer Webhook/i)).length
    ).toBeGreaterThan(0);

    const installBtn = screen.getByRole("button", {
      name: /Install outwriter CLI to PATH/i,
    });
    await user.click(installBtn);
    expect(
      (await screen.findAllByText(/\.local\/bin\/outwriter/i)).length
    ).toBeGreaterThan(0);
  });

  it("preserves S3 secret_ref, validates partial/credentialless S3 configs, persists Vault credentials, and clears S3 config when blank", async () => {
    const user = userEvent.setup();
    const saveCredsSpy = vi.spyOn(ipc, "saveS3Credentials");
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", {
        name: /Asset Storage & Workspace Sync/i,
      })
    );

    const endpointInput = screen.getByLabelText("S3 Endpoint URL");
    const bucketInput = screen.getByLabelText("S3 Bucket Name");
    const publicBaseInput = screen.getByLabelText("S3 Public HTTPS Base URL");

    // 1. AcmeAPI starts with secret_ref: "s3_prod-acmeapi"; updating bucket without re-entering keys must preserve secret_ref
    await user.clear(bucketInput);
    await user.type(bucketInput, "acmeapi-updated-bucket");
    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    expect(
      await screen.findByText(/Saved settings for AcmeAPI/i)
    ).toBeInTheDocument();

    let products = await ipc.listProducts();
    let richProd = products.find((p) => p.id === "prod-acmeapi")!;
    let parsedCfg = JSON.parse(richProd.asset_store_config_json) as Record<
      string,
      string
    >;
    expect(parsedCfg.bucket).toBe("acmeapi-updated-bucket");
    expect(parsedCfg.secret_ref).toBe("s3_prod-acmeapi");

    // 2. Partial S3 config (blank bucket while endpoint & public base remain) shows validation error
    await user.clear(bucketInput);
    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Incomplete S3\/R2 configuration/i
    );

    // 3. Clearing all three S3 URL/bucket inputs resets asset_store_config_json to "{}"
    await user.clear(endpointInput);
    await user.clear(publicBaseInput);
    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    expect(
      await screen.findByText(/Saved settings for AcmeAPI/i)
    ).toBeInTheDocument();

    products = await ipc.listProducts();
    richProd = products.find((p) => p.id === "prod-acmeapi")!;
    expect(richProd.asset_store_config_json).toBe("{}");

    // 4. Switch to Northstar (no existing secret_ref): refuse non-empty S3 config without credentials, then save with Vault credentials
    const switcher = screen.getByLabelText(/Active Product Workspace/i);
    await user.selectOptions(switcher, "prod-northstar");

    await user.type(
      screen.getByLabelText("S3 Endpoint URL"),
      "https://northstar.r2.cloudflarestorage.com"
    );
    await user.type(screen.getByLabelText("S3 Bucket Name"), "northstar-assets");
    await user.type(
      screen.getByLabelText("S3 Public HTTPS Base URL"),
      "https://cdn.northstar.example/blog"
    );
    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /S3\/R2 credentials required/i
    );

    await user.type(
      screen.getByLabelText("S3 Access Key ID"),
      "AKIA_NORTHSTAR_KEY"
    );
    await user.type(
      screen.getByLabelText("S3 Secret Access Key"),
      "SECRET_NORTHSTAR_VALUE"
    );
    await user.click(screen.getByRole("button", { name: /Save Settings/i }));
    expect(
      await screen.findByText(/Saved settings for Northstar/i)
    ).toBeInTheDocument();
    expect(saveCredsSpy).toHaveBeenCalledWith(
      "prod-northstar",
      "AKIA_NORTHSTAR_KEY",
      "SECRET_NORTHSTAR_VALUE"
    );

    products = await ipc.listProducts();
    const northstarProd = products.find((p) => p.id === "prod-northstar")!;
    parsedCfg = JSON.parse(northstarProd.asset_store_config_json) as Record<
      string,
      string
    >;
    expect(parsedCfg.secret_ref).toBe("s3_prod-northstar");
    expect(parsedCfg.bucket).toBe("northstar-assets");
  });

  it("initializes PlannerView dates from current UTC date and isolates/reloads keyword chat conversations across workspace switches", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content Planner/i }));

    const now = new Date();
    const expectedMonthLabel = new Date(
      Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), 1)
    ).toLocaleString("en-US", {
      month: "long",
      year: "numeric",
      timeZone: "UTC",
    });
    const expectedIsoDate = `${now.getUTCFullYear()}-${String(
      now.getUTCMonth() + 1
    ).padStart(2, "0")}-${String(now.getUTCDate()).padStart(2, "0")}`;

    expect(await screen.findByText(expectedMonthLabel)).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Stored Keywords/i }));
    const dateInput = screen.getByLabelText(/Target UTC Date/i);
    expect(dateInput).toHaveValue(expectedIsoDate);

    // Open Research Keywords chat in AcmeAPI and send a message
    await user.click(
      screen.getByRole("button", { name: /Research Keywords/i })
    );
    const drawer = await screen.findByTestId("keyword-chat-drawer");
    const chatInput = within(drawer).getByLabelText(/Keyword chat message/i);
    await user.type(chatInput, "Find enrichment API cluster keywords");
    await user.click(within(drawer).getByRole("button", { name: /^Send$/i }));

    expect(
      await within(drawer).findByText(/realtime contact enrichment api/i)
    ).toBeInTheDocument();

    // Switch workspace to Northstar -> AcmeAPI chat history must clear immediately
    const switcher = screen.getByLabelText(/Active Product Workspace/i);
    await user.selectOptions(switcher, "prod-northstar");

    await waitFor(() => {
      expect(
        within(drawer).queryByText(/Find enrichment API cluster keywords/i)
      ).not.toBeInTheDocument();
      expect(
        within(drawer).queryByText(/realtime contact enrichment api/i)
      ).not.toBeInTheDocument();
    });

    // Switch back to AcmeAPI -> persisted AcmeAPI conversation reloads automatically
    await user.selectOptions(switcher, "prod-acmeapi");
    expect(
      await within(drawer).findByText(/Find enrichment API cluster keywords/i)
    ).toBeInTheDocument();
    expect(
      await within(drawer).findByText(/realtime contact enrichment api/i)
    ).toBeInTheDocument();
  });

  it("surfaces rejected IPC promises and malformed bundle JSON in role=alert banners, clears stuck streaming state, and refreshes relations after bundle import", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // 1. PlannerView streaming chat failure clears activeToolName & streamingDisplay and shows alert
    await user.click(screen.getByRole("button", { name: /Content Planner/i }));
    await user.click(
      screen.getByRole("button", { name: /Research Keywords/i })
    );
    const drawer = await screen.findByTestId("keyword-chat-drawer");

    act(() => {
      emitMockEvent("keyword-chat:event", {
        product_id: "prod-acmeapi",
        conversation_id: "conv-fail-1",
        event: { type: "tool_start", data: "serp_difficulty_probe" },
      });
      emitMockEvent("keyword-chat:event", {
        product_id: "prod-acmeapi",
        conversation_id: "conv-fail-1",
        event: { type: "token", data: "Partial stream before CLI crash..." },
      });
    });
    expect(
      await within(drawer).findByText(/Executing tool: serp_difficulty_probe/i)
    ).toBeInTheDocument();

    vi.spyOn(ipc, "sendKeywordChat").mockRejectedValueOnce(
      new Error("All local CLI providers exhausted quota")
    );
    await user.type(
      within(drawer).getByLabelText(/Keyword chat message/i),
      "Retry research"
    );
    await user.click(within(drawer).getByRole("button", { name: /^Send$/i }));

    expect(await within(drawer).findByRole("alert")).toHaveTextContent(
      /All local CLI providers exhausted quota/i
    );
    expect(
      within(drawer).queryByText(/Executing tool: serp_difficulty_probe/i)
    ).not.toBeInTheDocument();
    expect(
      within(drawer).queryByTestId("streaming-chat-bubble")
    ).not.toBeInTheDocument();

    await user.click(
      within(drawer).getByRole("button", {
        name: /Close Research Keywords Drawer/i,
      })
    );

    // 2. SettingsView malformed bundle JSON surfaces alert; valid bundle import refreshes product & competitors
    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", {
        name: /Asset Storage & Workspace Sync/i,
      })
    );

    const bundleTextarea = screen.getByPlaceholderText(
      /Click Export Workspace JSON/i
    );
    await user.type(bundleTextarea, "{{not-valid-json");
    await user.click(
      screen.getByRole("button", { name: /Import & Merge JSON/i })
    );
    expect(await screen.findByRole("alert")).toBeInTheDocument();

    const exported = await ipc.exportProductBundle("prod-acmeapi");
    exported.competitors.push({
      id: "comp-imported-zoominfo",
      product_id: "prod-acmeapi",
      name: "ZoomInfo",
      domain: "zoominfo.com",
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    });
    await user.clear(bundleTextarea);
    // Paste JSON cleanly without userEvent brace interpretation
    await act(async () => {
      bundleTextarea.focus();
      await user.paste(JSON.stringify(exported));
    });
    await user.click(
      screen.getByRole("button", { name: /Import & Merge JSON/i })
    );
    expect(
      await screen.findByText(/Merged workspace bundle/i)
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", {
        name: /Business & Audience\/Competitors/i,
      })
    );
    expect(await screen.findByText("ZoomInfo")).toBeInTheDocument();
  });

  it("escapes quotes, blocks unsafe URL schemes, roundtrips GFM constructs, and fetches getArticle once on ArticleEditorView mount", async () => {
    // 1. HTML quote escaping & safe URL scheme enforcement
    expect(escapeHtml('a "quoted" <tag> & more')).toBe(
      "a &quot;quoted&quot; &lt;tag&gt; &amp; more"
    );

    const xssHtml = markdownToHtml(
      [
        '[Evil JS](javascript:alert(1))',
        '![Evil Img](data:text/html,<script>alert(1)</script>)',
        '[Proto Rel](//evil.example.com/steal)',
        '![Quoted "Alt"](https://assets.acmeapi.example/cover.webp)',
        '[Attr "Breakout"](https://acmeapi.example/docs" onclick="evil)',
        '![Inline Data](data:image/png;base64,iVBORw0KGgo=)',
      ].join("\n\n")
    );

    expect(xssHtml).not.toContain("javascript:");
    expect(xssHtml).not.toContain("data:text/html");
    expect(xssHtml).not.toContain("//evil.example.com");
    expect(xssHtml).toContain('alt="Quoted &quot;Alt&quot;"');
    expect(xssHtml).toContain(
      'href="https://acmeapi.example/docs&quot; onclick=&quot;evil"'
    );
    expect(xssHtml).toContain('src="data:image/png;base64,iVBORw0KGgo="');

    const parsedDoc = new DOMParser().parseFromString(xssHtml, "text/html");
    const anchor = parsedDoc.querySelector("a");
    expect(anchor?.getAttribute("onclick")).toBeNull();

    // 2. Bidirectional GFM roundtrip: H5/H6, ordered list, blockquote, and language-tagged fenced code block
    const gfmSample = [
      "##### Deep H5 Benchmark",
      "###### Granular H6 Footnote",
      "> Verified 99.95% uptime SLA across batch endpoints.",
      "1. Authenticate with Bearer token\n2. Verify webhook payload schema",
      '```typescript\nconst header = "x-webhook-signature";\n```',
    ].join("\n\n");

    const renderedHtml = markdownToHtml(gfmSample);
    expect(renderedHtml).toContain("<h5>Deep H5 Benchmark</h5>");
    expect(renderedHtml).toContain("<h6>Granular H6 Footnote</h6>");
    expect(renderedHtml).toContain("<blockquote>");
    expect(renderedHtml).toContain("<ol><li>Authenticate with Bearer token</li>");
    expect(renderedHtml).toContain('<code class="language-typescript">');

    expect(htmlToMarkdown(renderedHtml)).toBe(gfmSample);

    // 3. Single getArticle fetch when mounting ArticleEditorView
    const getArticleSpy = vi.spyOn(ipc, "getArticle");
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content History/i }));
    await user.click(
      await screen.findByRole("button", {
        name: /Open Contact Enrichment API/i,
      })
    );

    await screen.findByTestId("seo-score-panel");
    // Wait a tick for TipTap useEditor initialization effect to settle
    await waitFor(() => {
      expect(document.querySelector(".ProseMirror")).not.toBeNull();
    });
    expect(getArticleSpy).toHaveBeenCalledTimes(1);
  });

  it("atomically reschedules calendar cards via drag-and-drop preserving id and quality_answers_json and rejects full 3-slot days", async () => {
    const user = userEvent.setup();
    const moveSpy = vi.spyOn(ipc, "moveScheduledKeyword");
    const unschedSpy = vi.spyOn(ipc, "unscheduleKeyword");

    const now = new Date();
    const yyyy = now.getUTCFullYear();
    const mm = String(now.getUTCMonth() + 1).padStart(2, "0");
    const targetOpenDate = `${yyyy}-${mm}-21`;
    const targetFullDate = `${yyyy}-${mm}-24`;

    // Fill targetFullDate with 3 scheduled slots upfront
    await ipc.scheduleKeywords("prod-acmeapi", [
      {
        keyword: "full slot alpha",
        utc_scheduled_date: targetFullDate,
        stored_keyword_id: null,
        search_volume: 200,
        demand_tier: "medium",
        difficulty: 25,
        opportunity_score: 75,
        volume_source: "gsc",
        article_type: "guide",
        article_subtype: "how_to",
        target_length: "auto",
        quality_questions: [],
        generation_source: "chat",
        generation_context: "test",
      },
      {
        keyword: "full slot beta",
        utc_scheduled_date: targetFullDate,
        stored_keyword_id: null,
        search_volume: 200,
        demand_tier: "medium",
        difficulty: 25,
        opportunity_score: 75,
        volume_source: "gsc",
        article_type: "guide",
        article_subtype: "how_to",
        target_length: "auto",
        quality_questions: [],
        generation_source: "chat",
        generation_context: "test",
      },
      {
        keyword: "full slot gamma",
        utc_scheduled_date: targetFullDate,
        stored_keyword_id: null,
        search_volume: 200,
        demand_tier: "medium",
        difficulty: 25,
        opportunity_score: 75,
        volume_source: "gsc",
        article_type: "guide",
        article_subtype: "how_to",
        target_length: "auto",
        quality_questions: [],
        generation_source: "chat",
        generation_context: "test",
      },
    ]);

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Content Planner/i }));

    const cardLabel = await screen.findByText("apollo api alternatives");
    const draggableCard = cardLabel.closest("[draggable='true']")!;
    expect(draggableCard).not.toBeNull();

    // 1. Drag sched-1 onto open date 21 -> atomic moveScheduledKeyword preserves id & quality_answers_json
    const openDayCell = screen.getByTestId(`calendar-day-${targetOpenDate}`);
    fireEvent.dragStart(draggableCard);
    fireEvent.dragOver(openDayCell);
    fireEvent.drop(openDayCell);

    await waitFor(() => {
      expect(moveSpy).toHaveBeenCalledWith("sched-1", targetOpenDate);
    });
    expect(unschedSpy).not.toHaveBeenCalled();

    const afterMove = await ipc.listCalendar("prod-acmeapi");
    const movedCard = afterMove.find((c) => c.id === "sched-1")!;
    expect(movedCard.utc_scheduled_date).toBe(targetOpenDate);
    expect(movedCard.quality_answers_json).toContain("250 req/sec burst");

    // 2. Drag sched-1 onto full 3-slot date 24 -> surfaces alert and leaves card on targetOpenDate untouched
    const movedCardEl = (
      await within(openDayCell).findByText("apollo api alternatives")
    ).closest("[draggable='true']")!;
    const fullDayCell = screen.getByTestId(`calendar-day-${targetFullDate}`);
    fireEvent.dragStart(movedCardEl);
    fireEvent.dragOver(fullDayCell);
    fireEvent.drop(fullDayCell);

    expect(await screen.findByRole("alert")).toHaveTextContent(
      /maximum 3 scheduled slots/i
    );
    const afterRejected = (await ipc.listCalendar("prod-acmeapi")).find(
      (c) => c.id === "sched-1"
    )!;
    expect(afterRejected.utc_scheduled_date).toBe(targetOpenDate);
    expect(afterRejected.quality_answers_json).toContain("250 req/sec burst");
  });

  it("distinguishes Ready, Installed (Unverified), Needs Auth / Error, and Missing CLIs and restricts Send Test Delivery to webhook", async () => {
    const user = userEvent.setup();

    // 1. Startup getProviderHealth(false): 2 installed but unprobed, 1 missing
    vi.spyOn(ipc, "getProviderHealth").mockImplementation(async (probe) => {
      if (!probe) {
        return [
          {
            provider: "claude",
            available: true,
            ready: false,
            binary_path: "/opt/homebrew/bin/claude",
            version: "claude 1.0.24",
            error: null,
          },
          {
            provider: "codex",
            available: true,
            ready: false,
            binary_path: "/opt/homebrew/bin/codex",
            version: "codex 0.19.2",
            error: null,
          },
          {
            provider: "gemini",
            available: false,
            ready: false,
            binary_path: null,
            version: null,
            error: "gemini CLI binary not found",
          },
        ];
      }
      // Probed: claude ready, codex installed but unauthenticated error, gemini missing
      return [
        {
          provider: "claude",
          available: true,
          ready: true,
          binary_path: "/opt/homebrew/bin/claude",
          version: "claude 1.0.24",
          error: null,
        },
        {
          provider: "codex",
          available: true,
          ready: false,
          binary_path: "/opt/homebrew/bin/codex",
          version: "codex 0.19.2",
          error: "Authentication expired: run codex login",
        },
        {
          provider: "gemini",
          available: false,
          ready: false,
          binary_path: null,
          version: null,
          error: "gemini CLI binary not found",
        },
      ];
    });

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // Sidebar shows "2/3 installed" before readiness probe, NEVER "2/3 ready" or "3/3 ready"
    expect(
      screen.getByRole("button", { name: "2/3 installed" })
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Integrations & Doctor/i })
    );

    // Unprobed installed CLIs render "Installed (Unverified)", missing renders "Missing"
    expect(await screen.findAllByText("Installed (Unverified)")).toHaveLength(
      2
    );
    expect(screen.getByText("Missing")).toBeInTheDocument();

    // AcmeAPI has 2 integrations (1 webhook + 1 local_markdown): only 1 "Send Test Delivery" button renders!
    expect(
      screen.getAllByRole("button", { name: /Send Test Delivery/i })
    ).toHaveLength(1);

    // Click Probe Readiness -> claude becomes "Ready", codex becomes "Needs Auth / Error" with visible error message, sidebar shows "1/3 ready"
    await user.click(screen.getByRole("button", { name: /Probe Readiness/i }));
    expect(await screen.findByText("Needs Auth / Error")).toBeInTheDocument();
    expect(
      screen.getByText(/Authentication expired: run codex login/i)
    ).toBeInTheDocument();
    expect(screen.getByText("Ready")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "1/3 ready" })
    ).toBeInTheDocument();
  });

  it("fails closed on malformed fact_audit_json, blocks manual publish on slop or fact violations, and normalizes/renders cover image previews", async () => {
    expect(normalizeCoverStyleId("sketch")).toBe("sketch_cover");
    expect(normalizeCoverStyleId("blueprint")).toBe("blueprint");

    const user = userEvent.setup();
    const publishSpy = vi.spyOn(ipc, "publishArticle");

    // Corrupt fact_audit_json and set blueprint cover URL on initial AcmeAPI article to verify fail-closed parsing + style inference + <img> preview
    const articles = await ipc.listArticles("prod-acmeapi");
    const target = articles[0]!;
    await ipc.saveArticleEdits(target.id, {
      status: "ready",
      reason: "test_setup_ready",
    });
    const getOrig = ipc.getArticle.bind(ipc);
    let injectMalformedOnce = true;
    vi.spyOn(ipc, "getArticle").mockImplementation(async (id) => {
      const art = await getOrig(id);
      if (injectMalformedOnce && id === target.id) {
        injectMalformedOnce = false;
        return {
          ...art,
          status: "ready",
          image_url:
            "https://assets.acmeapi.example/blog/contact-enrichment-api-blueprint-cover.webp",
          fact_audit_json: "{malformed-json",
        };
      }
      return art;
    });

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content History/i }));
    await user.click(
      await screen.findByRole("button", {
        name: /Open Contact Enrichment API/i,
      })
    );

    // 1. Fail-closed fact_audit_json renders "Needs Fix" and malformed warning
    expect(await screen.findByText("Needs Fix")).toBeInTheDocument();
    expect(
      screen.getByText(/Stored fact_audit_json is malformed/i)
    ).toBeInTheDocument();

    // Cover image preview renders <img> and inferred "blueprint" style from URL
    expect(screen.getByText(/AcmeAPI · blueprint/i)).toBeInTheDocument();
    const coverImg = document.querySelector(
      'img[src="https://assets.acmeapi.example/blog/contact-enrichment-api-blueprint-cover.webp"]'
    );
    expect(coverImg).not.toBeNull();

    // 2. Inject banned slop word "delve" and click Publish Article -> blocked with role="alert", publishArticle NOT called
    await user.click(screen.getByRole("button", { name: /Raw Markdown/i }));
    const mdEditor = await screen.findByLabelText(/Raw Markdown Content/i);
    await user.type(mdEditor, "\n\nWe delve into metrics.");

    await user.click(screen.getByRole("button", { name: /Publish Article/i }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      /Cannot publish article: resolve all Business Knowledge fact-audit and no-ai-slop violations/i
    );
    expect(publishSpy).not.toHaveBeenCalled();

    // 3. Restore clean markdown and valid fact audit -> Publish Article succeeds!
    await ipc.saveArticleEdits(target.id, {
      content_markdown: target.content_markdown,
      fact_audit: { passed: true, violations: [] },
      status: "ready",
      reason: "restore_clean",
    });
    await user.clear(mdEditor);
    await act(async () => {
      mdEditor.focus();
      await user.paste(target.content_markdown);
    });
    await user.click(screen.getByRole("button", { name: /Publish Article/i }));
    await waitFor(() => {
      expect(publishSpy).toHaveBeenCalledTimes(1);
    });
  });

  it("renders inline local ./assets/*.webp diagrams inside TipTap HTML without bloating Markdown and configures DESIGN.md plus Sanity and Payload CMS publishers", async () => {
    const fakeWebpDataUrl = "data:image/webp;base64,UklGRhIAAABXRUJQVlA4TAYAAAAv";
    const forwardMap = {
      "./assets/workflow-infographic.webp": fakeWebpDataUrl,
    };
    const reverseMap = {
      [fakeWebpDataUrl]: "./assets/workflow-infographic.webp",
    };

    const mdWithInlineDiagram = [
      "## Five-Column Enrichment Table",
      "![Five-column enrichment flow](./assets/workflow-infographic.webp)",
      "Rows that pass the score gate trigger waterfall lookups.",
    ].join("\n\n");

    const inlineHtml = markdownToHtml(mdWithInlineDiagram, forwardMap);
    expect(inlineHtml).toContain(`src="${fakeWebpDataUrl}"`);
    expect(inlineHtml).toContain(
      'data-asset-src="./assets/workflow-infographic.webp"'
    );
    expect(htmlToMarkdown(inlineHtml, reverseMap)).toBe(mdWithInlineDiagram);

    // Even if an editor strips data-asset-src, reverseMap restores the clean ./assets/... path
    const strippedHtml = inlineHtml.replace(
      ' data-asset-src="./assets/workflow-infographic.webp"',
      ""
    );
    expect(htmlToMarkdown(strippedHtml, reverseMap)).toBe(mdWithInlineDiagram);

    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // Extract DESIGN.md in Articles & Settings -> Publishing & Visuals
    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", {
        name: /Publishing & Style/i,
      })
    );
    await user.click(
      screen.getByRole("button", { name: /Extract DESIGN\.md from Website/i })
    );
    const designTextarea = screen.getByLabelText(
      /Website DESIGN\.md Specification/i
    ) as HTMLTextAreaElement;
    await waitFor(() => {
      expect(designTextarea.value).toContain("Brand Design System (DESIGN.md)");
    });

    // Add Sanity CMS & Payload CMS integrations in Integrations & Doctor
    await user.click(
      screen.getByRole("button", { name: /Integrations & Doctor/i })
    );
    const kindSelect = screen.getByDisplayValue("Custom Bearer Webhook");
    await user.selectOptions(kindSelect, "sanity");
    expect(screen.getByText("Sanity Project ID")).toBeInTheDocument();
    expect(screen.getByLabelText("Body Field")).toHaveValue("body");
    expect(screen.getByLabelText("Body Format")).toHaveValue("portable_text");

    await user.selectOptions(kindSelect, "payload");
    expect(screen.getByText("Payload CMS Site Base URL")).toBeInTheDocument();
  });

  it("defaults GSC Auth Mode to direct Service Account JSON and caches local cover asset reads across keystrokes", async () => {
    const user = userEvent.setup();
    const readAssetSpy = vi
      .spyOn(ipc, "readLocalAssetDataUrl")
      .mockResolvedValue(
        "data:image/webp;base64,UklGRhIAAABXRUJQVlA4TAYAAAAv"
      );

    // Clear existing GSC connection on prod-northstar so Settings -> GSC shows default mode
    vi.spyOn(ipc, "getGscConnection").mockResolvedValueOnce(null);

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    const switcher = screen.getByLabelText(/Active Product Workspace/i);
    await user.selectOptions(switcher, "prod-northstar");
    expect(await screen.findByText("Northstar")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", { name: /Google Search Console/i })
    );

    const authSelect = screen.getByLabelText(
      /Auth Mode/i
    ) as HTMLSelectElement;
    expect(authSelect.value).toBe("service_account");
    expect(
      screen.getByText(/Direct Google Search Console API Setup/i)
    ).toBeInTheDocument();

    // Switch back to AcmeAPI article editor with a local cover path and verify cover read is not repeated on typing
    await user.selectOptions(switcher, "prod-acmeapi");
    const articles = await ipc.listArticles("prod-acmeapi");
    const target = articles[0]!;
    const getOrig = ipc.getArticle.bind(ipc);
    vi.spyOn(ipc, "getArticle").mockImplementation(async (id) => {
      const art = await getOrig(id);
      return id === target.id
        ? {
            ...art,
            image_url: null,
            image_local_path: "./assets/local-cover.webp",
          }
        : art;
    });

    await user.click(screen.getByRole("button", { name: /Content History/i }));
    await user.click(
      await screen.findByRole("button", {
        name: /Open Contact Enrichment API/i,
      })
    );
    await waitFor(() => {
      expect(readAssetSpy).toHaveBeenCalledWith("./assets/local-cover.webp");
    });
    const callsAfterLoad = readAssetSpy.mock.calls.filter(
      (c) => c[0] === "./assets/local-cover.webp"
    ).length;

    await user.click(screen.getByRole("button", { name: /Raw Markdown/i }));
    const mdEditor = await screen.findByLabelText(/Raw Markdown Content/i);
    await user.type(mdEditor, "\n\nExtra paragraph.");
    expect(
      readAssetSpy.mock.calls.filter(
        (c) => c[0] === "./assets/local-cover.webp"
      ).length
    ).toBe(callsAfterLoad);
  });

  it("configures local model routing with Detect Models and displays Claude vs ChatGPT/Antigravity image guidance", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    // Publishing & Style shows explicit Claude vs ChatGPT/Antigravity image notice
    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", { name: /Publishing & Style/i })
    );
    expect(
      screen.getByText(/Claude cannot generate raster images natively/i)
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Google Antigravity \/ Gemini/i)
    ).toBeInTheDocument();

    // Integrations & Doctor: detect local models, select qwen2.5:32b, switch primary provider to local_model, and save
    await user.click(
      screen.getByRole("button", { name: /Integrations & Doctor/i })
    );
    expect(
      await screen.findByText(/Claude cannot generate raster images natively/i)
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("checkbox", {
        name: /Enable Local Model Server/i,
      })
    );
    await user.click(screen.getByRole("button", { name: /Detect Models/i }));
    const detectedSelect = await screen.findByLabelText(/Detected Local Model/i);
    await user.selectOptions(detectedSelect, "qwen2.5:32b");

    const primarySelect = screen.getByLabelText(/Primary Provider Routing/i);
    await user.selectOptions(primarySelect, "local_model");

    await user.click(
      screen.getByRole("button", { name: /Save Model Routing/i })
    );

    const updated = await ipc.getMachineSettings();
    const parsed = JSON.parse(updated.model_config_json ?? "{}");
    expect(parsed.preferred_provider).toBe("local_model");
    expect(parsed.local_model.enabled).toBe(true);
    expect(parsed.local_model.model).toBe("qwen2.5:32b");
  });

  it("normalizes website URLs safely and guides fresh-install users through 4-step onboarding, pre-workspace Doctor, and Home setup checklist", async () => {
    expect(normalizeWebsiteUrl("acme.example")).toEqual({
      ok: true,
      url: "https://acme.example",
    });
    expect(normalizeWebsiteUrl("https://https://acme.example/")).toEqual({
      ok: true,
      url: "https://acme.example",
    });
    expect(normalizeWebsiteUrl("javascript:alert(1)").ok).toBe(false);
    expect(normalizeWebsiteUrl("file:///etc/passwd").ok).toBe(false);

    expect(
      formatProviderDetail({
        provider: "gemini",
        available: false,
        ready: false,
        binary_path: null,
        version: null,
        error: "not found in PATH",
      })
    ).toBe("Not found in PATH");

    const user = userEvent.setup();
    vi.spyOn(ipc, "listProducts").mockResolvedValue([]);
    vi.spyOn(ipc, "getProviderHealth").mockResolvedValue([
      {
        provider: "claude",
        available: true,
        ready: true,
        binary_path: "/opt/homebrew/bin/claude",
        version: "2.1.0",
        error: null,
      },
      {
        provider: "codex",
        available: false,
        ready: false,
        binary_path: null,
        version: null,
        error: "not found in PATH",
      },
      {
        provider: "gemini",
        available: false,
        ready: false,
        binary_path: null,
        version: null,
        error: "not found in PATH",
      },
    ]);
    const upsertSpy = vi.spyOn(ipc, "upsertProduct").mockResolvedValue({
      id: "prod-new",
      name: "FreshSite",
      website_url: "https://freshsite.example",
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
      created_at: "2026-12-29T00:00:00Z",
      updated_at: "2026-12-29T00:00:00Z",
    });
    const rereadSpy = vi.spyOn(ipc, "rereadWebsite").mockResolvedValue({
      pages_discovered: 5,
      pages_ingested: 5,
      pages_skipped_unchanged: 0,
      facts_added: 12,
      facts_superseded: 0,
    });
    const syncDesignSpy = vi
      .spyOn(ipc, "syncProductDesignSystem")
      .mockResolvedValue({
        product: {
          id: "prod-new",
          name: "FreshSite",
          website_url: "https://freshsite.example",
          blog_path_prefixes_json: '["/blog/"]',
          language: "en",
          country: "US",
          description_md: "",
          brand_color: "#4a3fd6",
          design_md: "# FreshSite DESIGN.md",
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
          created_at: "2026-12-29T00:00:00Z",
          updated_at: "2026-12-29T00:00:00Z",
        },
        tokens: {
          theme_mode: "light",
          canvas_bg: "#ffffff",
          surface_bg: "#ffffff",
          surface_alt_bg: "#f8fafc",
          border_color: "#cbd5e1",
          grid_pattern: "dots",
          grid_color: "#cbd5e1",
          primary_accent: "#4a3fd6",
          secondary_accent: "#818cf8",
          verified_accent: "#10b981",
          text_primary: "#0f172a",
          text_secondary: "#475569",
          heading_font: "Inter",
          body_font: "Inter",
          mono_font: "JetBrains Mono",
          badge_label: "// GUIDE",
          illustration_rules: "Clean cards.",
        },
        design_md: "# FreshSite DESIGN.md",
        saved_file_path: null,
      });
    vi.spyOn(ipc, "listFacts").mockResolvedValue([]);
    vi.spyOn(ipc, "listKnowledgeSources").mockResolvedValue([]);
    vi.spyOn(ipc, "listIntegrations").mockResolvedValue([]);
    vi.spyOn(ipc, "getGscConnection").mockResolvedValue(null);
    vi.spyOn(ipc, "listGscMetrics").mockResolvedValue([]);
    vi.spyOn(ipc, "listArticles").mockResolvedValue([]);
    vi.spyOn(ipc, "listCalendar").mockResolvedValue([]);
    vi.spyOn(ipc, "listStoredKeywords").mockResolvedValue([]);
    vi.spyOn(ipc, "listImprovements").mockResolvedValue([]);
    vi.spyOn(ipc, "listCitations").mockResolvedValue({
      product_id: "prod-new",
      total_questions: 0,
      rows: [],
      per_engine: [],
      cited_listicles: [],
    });

    render(<App />);

    // Step 1 of Onboarding renders on 0 products
    expect(await screen.findByText("Set Up OutWriter")).toBeInTheDocument();
    expect(
      screen.getByText(/1\. Verify Your Local AI Engine/i)
    ).toBeInTheDocument();

    // Product-only nav items are disabled until a product exists, while Integrations & Doctor is reachable
    expect(
      screen.getByRole("button", { name: /Business Knowledge/i })
    ).toBeDisabled();
    await user.click(
      screen.getByRole("button", { name: /Integrations & Doctor/i })
    );
    expect(
      await screen.findByText(/Create a product workspace first/i)
    ).toBeInTheDocument();
    expect(
      screen.queryByText(/Not found in PATH · not found in PATH/i)
    ).not.toBeInTheDocument();

    // Return to Setup Wizard (Home) -> Continue to Step 2
    await user.click(screen.getByRole("button", { name: /^Home$/i }));
    await user.click(
      await screen.findByRole("button", { name: /Continue to Website Setup/i })
    );

    await user.type(screen.getByLabelText(/Product Name/i), "FreshSite");
    await user.type(screen.getByLabelText(/Website URL/i), "freshsite.example");
    await user.click(
      screen.getByRole("button", { name: /Create & Crawl Workspace/i })
    );

    await waitFor(() => expect(upsertSpy).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(rereadSpy).toHaveBeenCalledWith("prod-new", false));
    await waitFor(() =>
      expect(syncDesignSpy).toHaveBeenCalledWith("prod-new", false)
    );

    // Step 3 -> Skip -> Step 4 -> Skip & Open Dashboard
    await user.click(
      await screen.findByRole("button", { name: /Skip for now/i })
    );
    await user.click(
      await screen.findByRole("button", { name: /Skip & Open Dashboard/i })
    );

    // HomeView shows Setup Checklist + Connect GSC CTA instead of Sync GSC 28d
    expect(
      await screen.findByText(/Workspace Setup Checklist/i)
    ).toBeInTheDocument();
    expect(
      screen.getAllByRole("button", { name: /Connect GSC/i }).length
    ).toBeGreaterThanOrEqual(1);

    // KnowledgeView empty state shows Crawl Website and zero FTS5 jargon
    await user.click(
      screen.getByRole("button", { name: /Business Knowledge/i })
    );
    expect(
      await screen.findByRole("button", { name: /^Crawl Website$/i })
    ).toBeInTheDocument();
    expect(screen.queryByPlaceholderText(/FTS5/i)).not.toBeInTheDocument();
  });

  it("shows in-app update banner on startup when update is available and checks updates manually in Integrations & Doctor", async () => {
    const user = userEvent.setup();
    const checkSpy = vi
      .spyOn(ipc, "checkForAppUpdate")
      .mockResolvedValueOnce({
        available: true,
        current_version: "0.1.0",
        version: "0.1.1",
        body: "Signed auto-updater release",
        pub_date: "2026-12-29T18:00:00Z",
      })
      .mockResolvedValueOnce({
        available: false,
        current_version: "0.1.0",
        version: null,
        body: null,
        pub_date: null,
      });
    const installSpy = vi
      .spyOn(ipc, "installAppUpdate")
      .mockResolvedValue(true);

    render(<App />);

    expect(
      await screen.findByText(/OutWriter v0\.1\.1 is available \(current v0\.1\.0\)\./i)
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Install & Restart/i })
    );
    await waitFor(() => expect(installSpy).toHaveBeenCalledTimes(1));

    await user.click(
      screen.getByRole("button", { name: /Integrations & Doctor/i })
    );
    await user.click(
      await screen.findByRole("button", { name: /Check for Updates/i })
    );

    expect(
      await screen.findByText(/You are on the latest version \(v0\.1\.0\)\./i)
    ).toBeInTheDocument();
    expect(checkSpy).toHaveBeenCalledTimes(2);
  });

  it("auto-opens BusinessFactsReviewModal for blocked articles and supports Re-Audit Facts and Force Push", async () => {
    const user = userEvent.setup();
    const blockedArt = {
      id: "art-blocked-1",
      product_id: "prod-acme",
      scheduled_keyword_id: null,
      keyword: "acme sla",
      title: "AcmeAPI SLA Guide",
      slug: "acme-sla-guide",
      meta_description: "SLA details",
      content_markdown: "# AcmeAPI SLA",
      content_html: "<h1>AcmeAPI SLA</h1>",
      content_collection: "blog" as const,
      target_path_prefix: "/blog/",
      image_url: null,
      image_local_path: null,
      image_alt: "Cover",
      tags_json: "[]",
      seo_score: 88,
      seo_breakdown_json: "{}",
      slop_lint_json: JSON.stringify({ passed: true, violations: [] }),
      fact_audit_json: JSON.stringify({
        passed: false,
        violations: [
          {
            quote: "99.999% uptime SLA",
            explanation: "Docs state 99.95% SLA",
            fix: "Change to 99.95%",
          },
        ],
      }),
      status: "human_review" as const,
      force_published: false,
      word_count: 850,
      published_at: null,
      publish_error: null,
      created_at: "2026-12-31T00:00:00Z",
      updated_at: "2026-12-31T00:00:00Z",
    };

    vi.spyOn(ipc, "listArticles").mockResolvedValue([blockedArt]);
    const reauditSpy = vi
      .spyOn(ipc, "reauditArticleFacts")
      .mockResolvedValue({
        ...blockedArt,
        fact_audit_json: JSON.stringify({ passed: false, violations: [] }),
      });
    const publishSpy = vi.spyOn(ipc, "publishArticle").mockResolvedValue({
      integration_id: "int-1",
      integration_kind: "local_markdown",
      mode: "create",
      delivered_at: "2026-12-31T00:00:00Z",
      remote_id: "post-1",
      remote_url: "https://acme.example/blog/acme-sla-guide",
      status_code: 200,
      local_paths: [],
      message: "Force published successfully",
    });

    render(<App />);

    expect(
      await screen.findByRole("dialog", { name: /Business Facts Review/i })
    ).toBeInTheDocument();
    expect(screen.getByText(/99\.999% uptime SLA/i)).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Re-run Fact Audit/i })
    );
    await waitFor(() =>
      expect(reauditSpy).toHaveBeenCalledWith("art-blocked-1")
    );

    await user.click(
      screen.getByRole("button", { name: /Okay, go ahead and publish/i })
    );
    await waitFor(() =>
      expect(publishSpy).toHaveBeenCalledWith(
        "art-blocked-1",
        null,
        "create",
        true
      )
    );
  });

  it("uploads, previews, and removes brand logo in Settings Publishing & Style", async () => {
    const user = userEvent.setup();
    const uploadSpy = vi.spyOn(ipc, "uploadProductLogo");
    const deleteSpy = vi.spyOn(ipc, "deleteProductLogo");

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Articles & Settings/i })
    );
    await user.click(
      await screen.findByRole("button", { name: /Publishing & Style/i })
    );

    const fileInput = screen.getByLabelText(
      /Primary Logo \(Light Covers\)/i
    ) as HTMLInputElement;
    const svgFile = new File(
      ['<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>'],
      "logo.svg",
      { type: "image/svg+xml" }
    );
    await user.upload(fileInput, svgFile);

    await waitFor(() =>
      expect(uploadSpy).toHaveBeenCalledWith(
        "prod-acmeapi",
        "light",
        "logo.svg",
        expect.any(String)
      )
    );

    const removeBtn = await screen.findByRole("button", {
      name: /Remove Primary Logo \(Light Covers\)/i,
    });
    await user.click(removeBtn);
    await waitFor(() =>
      expect(deleteSpy).toHaveBeenCalledWith("prod-acmeapi", "light")
    );
  });

  it("renders 5-column Planner Kanban, toggles Human Review hold, and publishes from Kanban", async () => {
    const user = userEvent.setup();
    const holdSpy = vi.spyOn(ipc, "setKeywordHumanReviewHold");
    const publishSpy = vi.spyOn(ipc, "publishArticle");

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /Content Planner/i }));
    await user.click(await screen.findByRole("button", { name: /^Kanban$/i }));

    expect(screen.getByTestId("kanban-col-upcoming")).toBeInTheDocument();
    expect(screen.getByTestId("kanban-col-in_review")).toBeInTheDocument();
    expect(screen.getByTestId("kanban-col-human_review")).toBeInTheDocument();
    expect(screen.getByTestId("kanban-col-completed")).toBeInTheDocument();
    expect(screen.getByTestId("kanban-col-published")).toBeInTheDocument();

    const holdBtns = screen.queryAllByRole("button", {
      name: /Hold for Human Review/i,
    });
    if (holdBtns.length > 0) {
      await user.click(holdBtns[0]);
      await waitFor(() => expect(holdSpy).toHaveBeenCalledTimes(1));
    }

    const completedCol = screen.getByTestId("kanban-col-completed");
    const publishBtns = within(completedCol).queryAllByRole("button", {
      name: /^Publish$/i,
    });
    if (publishBtns.length > 0) {
      await user.click(publishBtns[0]);
      await waitFor(() => expect(publishSpy).toHaveBeenCalled());
    }
  });

  it("renders Scalable Landing Pages hub recommendations, Quick Add, and CMS Schema Verification", async () => {
    const user = userEvent.setup();
    const quickAddSpy = vi.spyOn(ipc, "quickAddScalablePages");
    const verifySpy = vi.spyOn(ipc, "verifyCmsSchema");

    render(<App />);
    expect(await screen.findByText("AcmeAPI")).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /Scalable Landing Pages/i })
    );

    expect(
      await screen.findByText(/Recommended Scalable Hubs for AcmeAPI/i)
    ).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^Table$/i }));
    await user.click(screen.getByRole("button", { name: /^Kanban$/i }));

    await user.click(screen.getByRole("button", { name: /Quick Add Terms/i }));
    const dialog = await screen.findByRole("dialog", {
      name: /Quick Add Scalable Pages/i,
    });
    await user.type(
      within(dialog).getByPlaceholderText(/What is Tax Nexus/i),
      "What is Idempotency"
    );
    await user.click(
      within(dialog).getByRole("button", { name: /^Add Terms$/i })
    );
    await waitFor(() => expect(quickAddSpy).toHaveBeenCalledTimes(1));

    await user.click(
      screen.getByRole("button", { name: /CMS Schema & Routing/i })
    );
    const drawer = await screen.findByRole("dialog", {
      name: /CMS Schema and Routing/i,
    });
    await user.click(
      within(drawer).getByRole("button", { name: /Verify Schema With Token/i })
    );
    await waitFor(() => expect(verifySpy).toHaveBeenCalledTimes(1));
  });
});
