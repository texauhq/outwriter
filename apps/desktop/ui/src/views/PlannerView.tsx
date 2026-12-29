import React, { useCallback, useEffect, useRef, useState } from "react";
import {
  BookMarked,
  Calendar as CalendarIcon,
  ChevronLeft,
  ChevronRight,
  HelpCircle,
  MessageSquare,
  Play,
  Send,
  Sparkles,
  X,
} from "lucide-react";
import {
  Article,
  KeywordChatMessage,
  KeywordRecord,
  PipelineProgress,
  PlaybookDto,
  Product,
  ScheduledKeyword,
  formatError,
  ipc,
  stripOutwriterToolFences,
  subscribeDesktopEvent,
} from "../lib/ipc";

interface PlannerViewProps {
  product: Product;
  onOpenArticle: (article: Article | string) => void;
}

function getTodayUtcParts(): {
  year: number;
  monthIndex: number;
  isoDate: string;
} {
  const now = new Date();
  const year = now.getUTCFullYear();
  const monthIndex = now.getUTCMonth();
  const mm = String(monthIndex + 1).padStart(2, "0");
  const dd = String(now.getUTCDate()).padStart(2, "0");
  return {
    year,
    monthIndex,
    isoDate: `${year}-${mm}-${dd}`,
  };
}

function getMonthDays(year: number, monthIndex: number): string[] {
  const daysInMonth = new Date(Date.UTC(year, monthIndex + 1, 0)).getUTCDate();
  const out: string[] = [];
  for (let d = 1; d <= daysInMonth; d += 1) {
    const mm = String(monthIndex + 1).padStart(2, "0");
    const dd = String(d).padStart(2, "0");
    out.push(`${year}-${mm}-${dd}`);
  }
  return out;
}

export default function PlannerView({
  product,
  onOpenArticle,
}: PlannerViewProps): React.ReactElement {
  const [viewMode, setViewMode] = useState<"calendar" | "backlog">("calendar");
  const [cursorYear, setCursorYear] = useState<number>(
    () => getTodayUtcParts().year
  );
  const [cursorMonth, setCursorMonth] = useState<number>(
    () => getTodayUtcParts().monthIndex
  );
  const [scheduled, setScheduled] = useState<ScheduledKeyword[]>([]);
  const [stored, setStored] = useState<KeywordRecord[]>([]);
  const [playbooks, setPlaybooks] = useState<PlaybookDto[]>([]);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  // Modals & Drawers
  const [showPlaybooks, setShowPlaybooks] = useState<boolean>(false);
  const [showChatDrawer, setShowChatDrawer] = useState<boolean>(false);
  const [qaTarget, setQaTarget] = useState<ScheduledKeyword | null>(null);
  const [qaAnswers, setQaAnswers] = useState<Record<string, string>>({});

  // Pipeline generation progress
  const [generatingId, setGeneratingId] = useState<string | null>(null);
  const [pipelineStage, setPipelineStage] = useState<PipelineProgress | null>(
    null
  );

  // Drag-and-drop state
  const [draggedCardId, setDraggedCardId] = useState<string | null>(null);

  // Streaming Keyword Research Chat state
  const [activeConversationId, setActiveConversationId] = useState<
    string | null
  >(null);
  const [chatMessages, setChatMessages] = useState<KeywordChatMessage[]>([]);
  const [chatInput, setChatInput] = useState<string>("");
  const [streamingDisplay, setStreamingDisplay] = useState<string>("");
  const [activeToolName, setActiveToolName] = useState<string | null>(null);
  const [sendingChat, setSendingChat] = useState<boolean>(false);
  const rawStreamBufferRef = useRef<string>("");

  // Schedule date picker for Stored Keywords
  const [scheduleDate, setScheduleDate] = useState<string>(
    () => getTodayUtcParts().isoDate
  );

  const loadPlannerData = useCallback(async () => {
    try {
      const [cal, backlog, pbs] = await Promise.all([
        ipc.listCalendar(product.id),
        ipc.listStoredKeywords(product.id),
        ipc.listPlaybooks(product.id),
      ]);
      setScheduled(cal);
      setStored(backlog);
      setPlaybooks(pbs);
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  }, [product.id]);

  useEffect(() => {
    void loadPlannerData();
  }, [loadPlannerData]);

  // Reset conversation/drawer state on workspace switch and load latest persisted conversation
  useEffect(() => {
    let cancelled = false;
    rawStreamBufferRef.current = "";
    setActiveConversationId(null);
    setChatMessages([]);
    setStreamingDisplay("");
    setActiveToolName(null);
    setSendingChat(false);
    setQaTarget(null);
    setQaAnswers({});
    setErrorMessage(null);

    const loadLatestConversation = async () => {
      try {
        const conversations = await ipc.listChatConversations(product.id);
        if (cancelled || conversations.length === 0) return;
        const latest = conversations[0];
        const msgs = await ipc.getChatMessages(latest.id);
        if (cancelled) return;
        const cleaned = msgs.map((m) =>
          m.role === "assistant"
            ? { ...m, content: stripOutwriterToolFences(m.content) }
            : m
        );
        setActiveConversationId((prev) => prev ?? latest.id);
        setChatMessages((prev) => (prev.length > 0 ? prev : cleaned));
      } catch (err) {
        if (!cancelled) {
          setErrorMessage(formatError(err));
        }
      }
    };

    void loadLatestConversation();
    return () => {
      cancelled = true;
    };
  }, [product.id]);

  // Subscribe to keyword-chat:event and pipeline:progress
  useEffect(() => {
    let unlistenChat: (() => void) | undefined;
    let unlistenProgress: (() => void) | undefined;

    void subscribeDesktopEvent("keyword-chat:event", (payload) => {
      if (payload.product_id !== product.id) return;
      const ev = payload.event;
      setActiveConversationId(payload.conversation_id);

      if (ev.type === "token") {
        rawStreamBufferRef.current += ev.data;
        setStreamingDisplay(
          stripOutwriterToolFences(rawStreamBufferRef.current)
        );
      } else if (ev.type === "tool_start") {
        setActiveToolName(ev.data);
      } else if (ev.type === "keywords" || ev.type === "scheduled") {
        void loadPlannerData();
      } else if (ev.type === "done") {
        rawStreamBufferRef.current = "";
        setStreamingDisplay("");
        setActiveToolName(null);
        const reconciledMsg: KeywordChatMessage = {
          ...ev.data.assistant_message,
          content: stripOutwriterToolFences(ev.data.assistant_message.content),
        };
        setChatMessages((prev) => {
          const withoutDup = prev.filter((m) => m.id !== reconciledMsg.id);
          return [...withoutDup, reconciledMsg];
        });
        void loadPlannerData();
      }
    }).then((fn) => {
      unlistenChat = fn;
    });

    void subscribeDesktopEvent("pipeline:progress", (prog) => {
      setPipelineStage(prog);
    }).then((fn) => {
      unlistenProgress = fn;
    });

    return () => {
      unlistenChat?.();
      unlistenProgress?.();
    };
  }, [product.id, loadPlannerData]);

  const monthDays = getMonthDays(cursorYear, cursorMonth);
  const monthLabel = new Date(Date.UTC(cursorYear, cursorMonth, 1)).toLocaleString(
    "en-US",
    { month: "long", year: "numeric", timeZone: "UTC" }
  );

  const handleStepMonth = (delta: number) => {
    const next = new Date(Date.UTC(cursorYear, cursorMonth + delta, 1));
    setCursorYear(next.getUTCFullYear());
    setCursorMonth(next.getUTCMonth());
  };

  const handleDropOnDate = async (targetDate: string) => {
    if (!draggedCardId) return;
    const card = scheduled.find((s) => s.id === draggedCardId);
    setDraggedCardId(null);
    if (!card || card.utc_scheduled_date === targetDate) return;

    setErrorMessage(null);
    try {
      await ipc.moveScheduledKeyword(card.id, targetDate);
      await loadPlannerData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleScheduleFromBacklog = async (kw: KeywordRecord) => {
    setErrorMessage(null);
    try {
      await ipc.scheduleKeywords(product.id, [
        {
          keyword: kw.keyword,
          utc_scheduled_date: scheduleDate,
          stored_keyword_id: kw.id,
          search_volume: kw.search_volume,
          demand_tier: kw.demand_tier,
          difficulty: kw.difficulty,
          opportunity_score: kw.opportunity_score,
          volume_source: kw.volume_source,
          article_type: kw.article_type,
          article_subtype: kw.article_subtype,
          target_length: kw.target_length,
          quality_questions: JSON.parse(
            kw.quality_questions_json || "[]"
          ) as string[],
          generation_source: kw.generation_source,
          generation_context: kw.generation_context,
          roll_overflow_to_next_day: true,
        },
      ]);
      await loadPlannerData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  const handleGenerateNow = async (sk: ScheduledKeyword) => {
    setErrorMessage(null);
    setGeneratingId(sk.id);
    setPipelineStage({
      job_run_id: "starting",
      scheduled_keyword_id: sk.id,
      stage_number: 1,
      stage: "serp_research",
      message: `Running 5-stage pipeline for "${sk.keyword}"...`,
    });
    try {
      const article = await ipc.generateArticleNow(sk.id);
      await loadPlannerData();
      onOpenArticle(article);
    } catch (err) {
      setErrorMessage(formatError(err));
    } finally {
      setGeneratingId(null);
      setPipelineStage(null);
    }
  };

  const handleLaunchPlaybook = async (pb: PlaybookDto) => {
    setErrorMessage(null);
    setShowPlaybooks(false);
    setShowChatDrawer(true);
    rawStreamBufferRef.current = "";
    setStreamingDisplay("");
    setActiveToolName(null);
    const optimisticUserMsg: KeywordChatMessage = {
      id: `local-user-${Date.now()}`,
      conversation_id: activeConversationId ?? "pending",
      product_id: product.id,
      role: "user",
      content: `[Playbook: ${pb.title}] ${pb.rendered_prompt}`,
      tool_payload_json: null,
      created_at: new Date().toISOString(),
      updated_at: new Date().toISOString(),
    };
    setChatMessages((prev) => [...prev, optimisticUserMsg]);
    setSendingChat(true);
    try {
      await ipc.sendKeywordChat({
        product_id: product.id,
        conversation_id: null,
        playbook_id: pb.id,
        user_message: "",
      });
    } catch (err) {
      rawStreamBufferRef.current = "";
      setStreamingDisplay("");
      setActiveToolName(null);
      setErrorMessage(formatError(err));
    } finally {
      setSendingChat(false);
    }
  };

  const handleSendChat = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!chatInput.trim() || sendingChat) return;
    setErrorMessage(null);
    const msgText = chatInput.trim();
    setChatInput("");
    rawStreamBufferRef.current = "";
    setStreamingDisplay("");
    setActiveToolName(null);
    setChatMessages((prev) => [
      ...prev,
      {
        id: `local-user-${Date.now()}`,
        conversation_id: activeConversationId ?? "pending",
        product_id: product.id,
        role: "user",
        content: msgText,
        tool_payload_json: null,
        created_at: new Date().toISOString(),
        updated_at: new Date().toISOString(),
      },
    ]);
    setSendingChat(true);
    try {
      await ipc.sendKeywordChat({
        product_id: product.id,
        conversation_id: activeConversationId,
        playbook_id: null,
        user_message: msgText,
      });
    } catch (err) {
      rawStreamBufferRef.current = "";
      setStreamingDisplay("");
      setActiveToolName(null);
      setErrorMessage(formatError(err));
    } finally {
      setSendingChat(false);
    }
  };

  const openQualityQuestions = (sk: ScheduledKeyword) => {
    setQaTarget(sk);
    try {
      setQaAnswers(
        JSON.parse(sk.quality_answers_json || "{}") as Record<string, string>
      );
    } catch {
      setQaAnswers({});
    }
  };

  const saveQualityAnswers = async () => {
    if (!qaTarget) return;
    setErrorMessage(null);
    try {
      await ipc.updateScheduledKeywordAnswers(
        qaTarget.id,
        JSON.stringify(qaAnswers)
      );
      setQaTarget(null);
      await loadPlannerData();
    } catch (err) {
      setErrorMessage(formatError(err));
    }
  };

  return (
    <div className="mx-auto max-w-7xl space-y-5 p-6">
      {/* Top Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-xl font-bold tracking-tight text-slate-900">
            Content Planner
          </h1>
          <p className="text-xs text-slate-500">
            Drag-and-drop UTC publishing calendar (max 3 slots/day), Stored Keywords backlog, and 7 pSEO Playbooks.
          </p>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <div className="inline-flex rounded-lg border border-slate-200 bg-white p-0.5">
            <button
              type="button"
              onClick={() => setViewMode("calendar")}
              className={`rounded-md px-3 py-1.5 text-xs font-medium ${
                viewMode === "calendar"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              Calendar ({scheduled.length})
            </button>
            <button
              type="button"
              onClick={() => setViewMode("backlog")}
              className={`rounded-md px-3 py-1.5 text-xs font-medium ${
                viewMode === "backlog"
                  ? "bg-[#4a3fd6] text-white"
                  : "text-slate-600 hover:text-slate-900"
              }`}
            >
              Stored Keywords ({stored.length})
            </button>
          </div>

          <button
            type="button"
            onClick={() => setShowPlaybooks(true)}
            className="ow-btn-subtle"
          >
            <BookMarked className="h-3.5 w-3.5" />
            pSEO Playbooks
          </button>

          <button
            type="button"
            onClick={() => setShowChatDrawer(true)}
            className="ow-btn-primary"
          >
            <MessageSquare className="h-3.5 w-3.5" />
            Research Keywords
          </button>
        </div>
      </div>

      {errorMessage && !showChatDrawer && (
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

      {/* Live 5-Stage Pipeline Progress Banner */}
      {pipelineStage && generatingId && (
        <div className="flex items-center justify-between rounded-xl border border-indigo-200 bg-indigo-50 px-4 py-3 text-xs text-indigo-950">
          <div className="flex items-center gap-2.5">
            <Sparkles className="h-4 w-4 animate-pulse text-[#4a3fd6]" />
            <span className="font-semibold">
              Stage {pipelineStage.stage_number}/5 ({pipelineStage.stage}):
            </span>
            <span>{pipelineStage.message}</span>
          </div>
        </div>
      )}

      {viewMode === "calendar" ? (
        <div className="space-y-3">
          {/* Month Switcher */}
          <div className="flex items-center justify-between rounded-xl border border-slate-200 bg-white px-4 py-2.5">
            <button
              type="button"
              aria-label="Previous Month"
              onClick={() => handleStepMonth(-1)}
              className="rounded-lg p-1.5 text-slate-600 hover:bg-slate-100"
            >
              <ChevronLeft className="h-4 w-4" />
            </button>
            <div className="flex items-center gap-2 text-sm font-semibold text-slate-900">
              <CalendarIcon className="h-4 w-4 text-[#4a3fd6]" />
              {monthLabel}
            </div>
            <button
              type="button"
              aria-label="Next Month"
              onClick={() => handleStepMonth(1)}
              className="rounded-lg p-1.5 text-slate-600 hover:bg-slate-100"
            >
              <ChevronRight className="h-4 w-4" />
            </button>
          </div>

          {/* UTC Weekday Header Row */}
          <div className="hidden grid-cols-7 gap-2.5 px-1 text-center text-[11px] font-semibold uppercase tracking-wider text-slate-400 lg:grid">
            {["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"].map((day) => (
              <div key={day}>{day}</div>
            ))}
          </div>

          {/* Monthly Calendar Grid */}
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 md:grid-cols-4 lg:grid-cols-7">
            {Array.from({
              length: new Date(Date.UTC(cursorYear, cursorMonth, 1)).getUTCDay(),
            }).map((_, idx) => (
              <div
                key={`leading-empty-${idx}`}
                aria-hidden="true"
                className="hidden min-h-[148px] rounded-xl border border-dashed border-slate-200/70 bg-slate-50/40 lg:block"
              />
            ))}
            {monthDays.map((dateStr) => {
              const dayItems = scheduled
                .filter((s) => s.utc_scheduled_date === dateStr)
                .sort((a, b) => a.slot_index - b.slot_index);
              const dayNumber = Number(dateStr.slice(-2));
              return (
                <div
                  key={dateStr}
                  data-testid={`calendar-day-${dateStr}`}
                  onDragOver={(e) => e.preventDefault()}
                  onDrop={() => void handleDropOnDate(dateStr)}
                  className="flex min-h-[148px] flex-col rounded-xl border border-slate-200 bg-white p-2.5 shadow-2xs"
                >
                  <div className="mb-2 flex items-center justify-between text-[11px]">
                    <span className="font-semibold text-slate-700">
                      {dayNumber}
                    </span>
                    <span className="text-[10px] text-slate-400">
                      {dayItems.length}/3 slots
                    </span>
                  </div>

                  <div className="flex-1 space-y-2">
                    {dayItems.map((sk) => (
                      <div
                        key={sk.id}
                        draggable={sk.status === "scheduled"}
                        onDragStart={() => setDraggedCardId(sk.id)}
                        className="rounded-lg border border-slate-200 bg-slate-50 p-2 text-xs shadow-2xs"
                      >
                        <div className="font-medium text-slate-900">
                          {sk.keyword}
                        </div>
                        <div className="mt-1 flex flex-wrap items-center gap-1 text-[10px] text-slate-500">
                          <span>KD {sk.difficulty}</span>
                          <span>·</span>
                          <span>Opp {sk.opportunity_score}</span>
                          <span>·</span>
                          <span className="font-medium text-[#4a3fd6]">
                            {sk.status}
                          </span>
                        </div>
                        <div className="mt-2.5 flex items-center justify-between gap-1">
                          <div className="flex flex-wrap items-center gap-1">
                            <button
                              type="button"
                              onClick={() => openQualityQuestions(sk)}
                              className="inline-flex items-center gap-1 rounded border border-slate-200 bg-white px-2 py-1 text-[11px] leading-none font-medium whitespace-nowrap text-slate-700 hover:bg-slate-100"
                            >
                              <HelpCircle className="h-3 w-3" />
                              Q&amp;A
                            </button>
                            {sk.article_id ? (
                              <button
                                type="button"
                                onClick={() => onOpenArticle(sk.article_id!)}
                                className="rounded bg-emerald-600 px-2 py-1 text-[11px] leading-none font-medium whitespace-nowrap text-white hover:bg-emerald-700"
                              >
                                Open Draft
                              </button>
                            ) : (
                              <button
                                type="button"
                                disabled={generatingId === sk.id}
                                onClick={() => void handleGenerateNow(sk)}
                                className="inline-flex items-center gap-1 rounded bg-[#4a3fd6] px-2 py-1 text-[11px] leading-none font-medium whitespace-nowrap text-white hover:bg-[#3d33b8] disabled:opacity-50"
                              >
                                <Play className="h-3 w-3" />
                                {generatingId === sk.id
                                  ? "Running..."
                                  : "Generate Now"}
                              </button>
                            )}
                          </div>
                          {sk.status === "scheduled" && (
                            <button
                              type="button"
                              aria-label={`Unschedule ${sk.keyword}`}
                              onClick={async () => {
                                setErrorMessage(null);
                                try {
                                  await ipc.unscheduleKeyword(sk.id);
                                  await loadPlannerData();
                                } catch (err) {
                                  setErrorMessage(formatError(err));
                                }
                              }}
                              className="rounded px-1.5 py-0.5 text-xs font-medium text-slate-400 hover:bg-rose-50 hover:text-rose-600"
                            >
                              ×
                            </button>
                          )}
                        </div>
                      </div>
                    ))}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      ) : (
        /* Stored Keywords Backlog Tab */
        <div className="rounded-xl border border-slate-200 bg-white p-5 shadow-xs">
          <div className="mb-4 flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                Stored Keywords Backlog ({stored.length})
              </h2>
              <p className="text-xs text-slate-500">
                Unscheduled opportunities discovered via pSEO Playbooks, Keyword Chat, and GSC.
              </p>
            </div>
            <div className="flex items-center gap-2 text-xs">
              <label
                htmlFor="target-sched-date"
                className="whitespace-nowrap text-slate-600"
              >
                Target UTC Date:
              </label>
              <input
                id="target-sched-date"
                type="date"
                value={scheduleDate}
                onChange={(e) => setScheduleDate(e.target.value)}
                className="ow-input w-auto"
              />
            </div>
          </div>

          <div className="overflow-x-auto">
            <table className="w-full text-left text-xs">
              <thead className="border-b border-slate-200 text-[11px] uppercase text-slate-500">
                <tr>
                  <th className="py-2 pr-4">Keyword</th>
                  <th className="px-3 py-2">Volume</th>
                  <th className="px-3 py-2">Difficulty</th>
                  <th className="px-3 py-2">Opportunity</th>
                  <th className="px-3 py-2">Format</th>
                  <th className="px-3 py-2">Source</th>
                  <th className="py-2 pl-3 text-right">Action</th>
                </tr>
              </thead>
              <tbody className="divide-y divide-slate-100">
                {stored.map((kw) => (
                  <tr key={kw.id}>
                    <td className="py-3 pr-4 font-medium text-slate-900">
                      {kw.keyword}
                    </td>
                    <td className="px-3 py-3 font-mono text-slate-600">
                      {kw.search_volume?.toLocaleString() ?? "—"}
                    </td>
                    <td className="px-3 py-3 font-mono text-slate-600">
                      {kw.difficulty}
                    </td>
                    <td className="px-3 py-3">
                      <span className="rounded-full bg-emerald-50 px-2 py-0.5 font-mono font-semibold text-emerald-700">
                        {kw.opportunity_score}
                      </span>
                    </td>
                    <td className="px-3 py-3 text-slate-600">
                      {kw.article_type} / {kw.article_subtype}
                    </td>
                    <td className="px-3 py-3 uppercase text-slate-500">
                      {kw.generation_source}
                    </td>
                    <td className="py-3 pl-3 text-right">
                      <button
                        type="button"
                        onClick={() => void handleScheduleFromBacklog(kw)}
                        className="ow-btn-primary"
                      >
                        Schedule
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </div>
      )}

      {/* All 7 Recovered pSEO Playbooks Modal */}
      {showPlaybooks && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="pSEO Playbooks"
          className="fixed inset-0 z-50 flex items-center justify-center bg-slate-900/45 p-4"
        >
          <div className="max-h-[85vh] w-full max-w-4xl overflow-y-auto rounded-2xl border border-slate-200 bg-white p-6 shadow-2xl">
            <div className="flex items-center justify-between">
              <div>
                <h2 className="text-lg font-bold text-slate-900">
                  pSEO Playbooks (7 Cluster Templates)
                </h2>
                <p className="text-xs text-slate-500">
                  Launch a cluster research workflow directly in the streaming Keyword Research agent.
                </p>
              </div>
              <button
                type="button"
                aria-label="Close pSEO Playbooks"
                onClick={() => setShowPlaybooks(false)}
                className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
              >
                <X className="h-5 w-5" />
              </button>
            </div>

            <div className="mt-5 grid grid-cols-1 gap-3.5 md:grid-cols-2">
              {playbooks.map((pb) => (
                <div
                  key={pb.id}
                  className="flex flex-col justify-between rounded-xl border border-slate-200 bg-slate-50/70 p-4"
                >
                  <div>
                    <div className="flex items-center justify-between gap-2">
                      <h3 className="text-sm font-semibold text-slate-900">
                        {pb.title}
                      </h3>
                      {pb.personalize_with_competitors && (
                        <span className="rounded-full bg-indigo-50 px-2 py-0.5 text-[10px] font-medium text-[#4a3fd6]">
                          Competitor-Aware
                        </span>
                      )}
                    </div>
                    <p className="mt-1 text-xs text-slate-600">
                      {pb.description}
                    </p>
                    <p className="mt-2 line-clamp-2 rounded bg-white p-2 font-mono text-[11px] text-slate-500 ring-1 ring-slate-200/70">
                      {pb.rendered_prompt}
                    </p>
                  </div>
                  <button
                    type="button"
                    onClick={() => void handleLaunchPlaybook(pb)}
                    className="ow-btn-primary mt-3 w-full"
                  >
                    Launch {pb.title} Cluster →
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {/* Quality Questions Drawer */}
      {qaTarget && (
        <div
          role="dialog"
          aria-modal="true"
          aria-label="Quality Questions"
          className="fixed inset-0 z-50 flex justify-end bg-slate-900/35"
        >
          <div className="flex h-full w-full max-w-md flex-col border-l border-slate-200 bg-white p-6 shadow-2xl">
            <div className="flex items-center justify-between">
              <div>
                <h2 className="text-base font-semibold text-slate-900">
                  Quality Questions
                </h2>
                <p className="text-xs text-slate-500">{qaTarget.keyword}</p>
              </div>
              <button
                type="button"
                onClick={() => setQaTarget(null)}
                className="rounded p-1 text-slate-400 hover:bg-slate-100"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="mt-4 flex-1 space-y-4 overflow-y-auto">
              {(
                JSON.parse(
                  qaTarget.quality_questions_json || "[]"
                ) as string[]
              ).map((q, idx) => (
                <div key={idx}>
                  <label className="block text-xs font-medium text-slate-800">
                    {q}
                  </label>
                  <textarea
                    rows={3}
                    value={qaAnswers[String(idx)] ?? ""}
                    onChange={(e) =>
                      setQaAnswers((prev) => ({
                        ...prev,
                        [String(idx)]: e.target.value,
                      }))
                    }
                    placeholder="Provide first-party product specifics or benchmarks..."
                    className="mt-1.5 w-full rounded-lg border border-slate-300 p-2.5 text-xs focus:border-[#4a3fd6] focus:outline-none"
                  />
                </div>
              ))}
            </div>

            <div className="mt-4 flex justify-end gap-2 border-t border-slate-100 pt-4">
              <button
                type="button"
                onClick={() => setQaTarget(null)}
                className="ow-btn-secondary"
              >
                Cancel
              </button>
              <button
                type="button"
                onClick={() => void saveQualityAnswers()}
                className="ow-btn-primary"
              >
                Save Answers
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Streaming Research Keywords Chat Drawer */}
      {showChatDrawer && (
        <div
          data-testid="keyword-chat-drawer"
          role="dialog"
          aria-modal="true"
          aria-label="Research Keywords Chat"
          className="fixed inset-y-0 right-0 z-50 flex w-full max-w-lg flex-col border-l border-slate-200 bg-white shadow-2xl"
        >
          <div className="flex items-center justify-between border-b border-slate-200 px-5 py-4">
            <div>
              <h2 className="text-sm font-semibold text-slate-900">
                Research Keywords ({product.name})
              </h2>
              <p className="text-[11px] text-slate-500">
                Streaming CLI agent · discovers, scores SERP KD, and schedules clusters
              </p>
            </div>
            <button
              type="button"
              aria-label="Close Research Keywords Drawer"
              onClick={() => setShowChatDrawer(false)}
              className="rounded-lg p-1.5 text-slate-400 hover:bg-slate-100 hover:text-slate-700"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="flex-1 space-y-3 overflow-y-auto p-5">
            {errorMessage && (
              <div
                role="alert"
                className="flex items-center justify-between gap-2 rounded-lg border border-rose-200 bg-rose-50 px-3.5 py-2.5 text-xs font-medium text-rose-900"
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

            {chatMessages.length === 0 && !streamingDisplay && (
              <div className="rounded-xl border border-dashed border-slate-200 bg-slate-50 p-4 text-xs text-slate-600">
                Ask for keyword clusters, competitor alternatives, or open{" "}
                <button
                  type="button"
                  onClick={() => {
                    setShowChatDrawer(false);
                    setShowPlaybooks(true);
                  }}
                  className="font-semibold text-[#4a3fd6] underline"
                >
                  pSEO Playbooks
                </button>{" "}
                to launch one of the 7 cluster templates.
              </div>
            )}

            {chatMessages.map((msg) => (
              <div
                key={msg.id}
                className={`rounded-xl px-3.5 py-2.5 text-xs leading-relaxed whitespace-pre-wrap ${
                  msg.role === "user"
                    ? "ml-8 bg-[#4a3fd6] text-white"
                    : "mr-6 border border-slate-200 bg-slate-50 text-slate-800"
                }`}
              >
                {msg.content}
              </div>
            ))}

            {activeToolName && (
              <div className="inline-flex items-center gap-1.5 rounded-full bg-indigo-50 px-3 py-1 text-[11px] font-medium text-[#4a3fd6]">
                <Sparkles className="h-3 w-3 animate-spin" />
                Executing tool: {activeToolName}
              </div>
            )}

            {streamingDisplay && (
              <div
                data-testid="streaming-chat-bubble"
                className="mr-6 rounded-xl border border-indigo-200 bg-indigo-50/50 px-3.5 py-2.5 text-xs leading-relaxed whitespace-pre-wrap text-slate-900"
              >
                {streamingDisplay}
              </div>
            )}
          </div>

          <form
            onSubmit={handleSendChat}
            className="flex items-center gap-2 border-t border-slate-200 p-4"
          >
            <input
              type="text"
              value={chatInput}
              onChange={(e) => setChatInput(e.target.value)}
              placeholder="Research high-intent keywords or ask to schedule..."
              aria-label="Keyword chat message"
              className="ow-input flex-1"
            />
            <button
              type="submit"
              disabled={sendingChat}
              className="ow-btn-primary"
            >
              <Send className="h-3.5 w-3.5" />
              Send
            </button>
          </form>
        </div>
      )}
    </div>
  );
}
