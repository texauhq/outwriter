pub mod chat;
pub mod links;
pub mod playbooks;
pub mod serp;

pub use chat::{
    ChatStreamEvent, ChatTurnResult, ImprovementSuggestion, KeywordChatService, MAX_SLOTS_PER_DAY,
    ScheduleBatchResult, ScheduleKeywordInput, SendChatMessageInput,
};
pub use links::{LinkTargetService, ManualLinkTargetInput, SitemapSyncSummary};
pub use playbooks::{PlaybookDef, PlaybookId, all_playbooks, get_playbook, render_playbook_prompt};
pub use serp::{
    KeywordMetrics, KeywordMetricsProvider, SerpAndGscMetricsProvider, SerpResult, SerpSignal,
    collect_serp_signals, compute_opportunity_score, fetch_google_autocomplete,
    parse_google_autocomplete_json, score_serp_difficulty,
};
