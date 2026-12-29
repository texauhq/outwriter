use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Semaphore, mpsc};

use crate::EngineError;
use crate::models::MachineSettings;

const CLAUDE_FIRST_CHAIN: &[CliKind] = &[CliKind::Claude, CliKind::Codex, CliKind::Gemini];
const CODEX_FIRST_CHAIN: &[CliKind] = &[CliKind::Codex, CliKind::Claude, CliKind::Gemini];
const GEMINI_FIRST_CHAIN: &[CliKind] = &[CliKind::Gemini, CliKind::Codex, CliKind::Claude];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CliKind {
    Claude,
    Codex,
    Gemini,
    LocalModel,
}

impl CliKind {
    pub const ALL: [CliKind; 3] = [CliKind::Claude, CliKind::Codex, CliKind::Gemini];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Gemini => "gemini",
            Self::LocalModel => "local_model",
        }
    }

    pub fn binary_name(&self) -> &'static str {
        self.as_str()
    }
}

impl fmt::Display for CliKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CliKind {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "gemini" => Ok(Self::Gemini),
            "local_model" => Ok(Self::LocalModel),
            other => Err(EngineError::Validation(format!(
                "invalid cli provider kind: {other}"
            ))),
        }
    }
}

pub const DEFAULT_LOCAL_MODEL_BASE_URL: &str = "http://127.0.0.1:11434/v1";

fn default_local_model_base_url() -> String {
    DEFAULT_LOCAL_MODEL_BASE_URL.to_string()
}

fn default_preferred_provider() -> String {
    "auto".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalModelConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_local_model_base_url")]
    pub base_url: String,
    #[serde(default)]
    pub model: String,
}

impl Default for LocalModelConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            base_url: default_local_model_base_url(),
            model: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineModelConfig {
    /// "auto" | "claude" | "codex" | "gemini" | "local_model"
    #[serde(default = "default_preferred_provider")]
    pub preferred_provider: String,
    /// Optional per-CLI `--model` override keyed by "claude", "codex", "gemini"
    #[serde(default)]
    pub cli_models: HashMap<String, String>,
    #[serde(default)]
    pub local_model: LocalModelConfig,
}

impl Default for MachineModelConfig {
    fn default() -> Self {
        Self {
            preferred_provider: default_preferred_provider(),
            cli_models: HashMap::new(),
            local_model: LocalModelConfig::default(),
        }
    }
}

fn is_loopback_http_host(host: &str) -> bool {
    let trimmed = host.trim().trim_start_matches('[').trim_end_matches(']');
    trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "::1"
}

pub fn validate_local_model_base_url(raw: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EngineError::Validation(
            "local model base_url must not be empty".to_string(),
        ));
    }
    let parsed = url::Url::parse(trimmed).map_err(|e| {
        EngineError::Validation(format!("invalid local model base_url '{trimmed}': {e}"))
    })?;
    let host = parsed.host_str().ok_or_else(|| {
        EngineError::Validation(format!("local model base_url missing host: {trimmed}"))
    })?;
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback_http_host(host) => {}
        "http" => {
            return Err(EngineError::Validation(format!(
                "local model base_url must use https:// for non-loopback hosts (got {trimmed})"
            )));
        }
        other => {
            return Err(EngineError::Validation(format!(
                "local model base_url must use http:// (loopback) or https:// (got {other})"
            )));
        }
    }
    Ok(trimmed.trim_end_matches('/').to_string())
}

fn validate_model_name(label: &str, raw: &str) -> Result<String, EngineError> {
    let trimmed = raw.trim();
    if trimmed.starts_with('-') {
        return Err(EngineError::Validation(format!(
            "{label} model name must not start with '-': {trimmed}"
        )));
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err(EngineError::Validation(format!(
            "{label} model name contains control characters"
        )));
    }
    Ok(trimmed.to_string())
}

fn build_local_model_http_client(base_url: &str) -> reqwest::Client {
    let mut builder = reqwest::Client::builder()
        .user_agent("OutWriter/0.1")
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(120));
    if url::Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(is_loopback_http_host))
        .unwrap_or(false)
    {
        builder = builder.no_proxy();
    }
    builder.build().unwrap_or_else(|_| reqwest::Client::new())
}

pub async fn discover_local_models(base_url: &str) -> Result<Vec<String>, EngineError> {
    let normalized = validate_local_model_base_url(base_url)?;
    let client = build_local_model_http_client(&normalized);
    let mut found = std::collections::BTreeSet::new();

    // 1. OpenAI-compatible GET <base_url>/models (Ollama /v1, LM Studio, llama.cpp, vLLM)
    let models_url = format!("{normalized}/models");
    let mut req = client.get(&models_url);
    if let Ok(key) = std::env::var("OUTWRITER_LOCAL_MODEL_API_KEY")
        && !key.trim().is_empty()
    {
        req = req.bearer_auth(key.trim());
    }
    if let Ok(resp) = req.send().await
        && resp.status().is_success()
        && let Ok(json_val) = resp.json::<serde_json::Value>().await
        && let Some(arr) = json_val.get("data").and_then(|v| v.as_array())
    {
        for item in arr {
            if let Some(id) = item.get("id").and_then(|v| v.as_str()) {
                let clean = id.trim();
                if !clean.is_empty() {
                    found.insert(clean.to_string());
                }
            }
        }
    }

    // 2. Ollama native fallback GET <origin>/api/tags
    if found.is_empty()
        && let Ok(parsed) = url::Url::parse(&normalized)
    {
        let origin = format!(
            "{}://{}{}",
            parsed.scheme(),
            parsed.host_str().unwrap_or("127.0.0.1"),
            parsed
                .port()
                .map(|p| format!(":{p}"))
                .unwrap_or_default()
        );
        let tags_url = format!("{origin}/api/tags");
        if let Ok(resp) = client.get(&tags_url).send().await
            && resp.status().is_success()
            && let Ok(json_val) = resp.json::<serde_json::Value>().await
            && let Some(arr) = json_val.get("models").and_then(|v| v.as_array())
        {
            for item in arr {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    let clean = name.trim();
                    if !clean.is_empty() {
                        found.insert(clean.to_string());
                    }
                }
            }
        }
    }

    Ok(found.into_iter().collect())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageRole {
    SerpResearch,
    KeywordChat,
    FactExtraction,
    ArticleDraft,
    SlopEditor,
    FactAuditor,
    SvgDesigner,
}

impl StageRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::SerpResearch => "serp_research",
            Self::KeywordChat => "keyword_chat",
            Self::FactExtraction => "fact_extraction",
            Self::ArticleDraft => "article_draft",
            Self::SlopEditor => "slop_editor",
            Self::FactAuditor => "fact_auditor",
            Self::SvgDesigner => "svg_designer",
        }
    }

    pub fn default_provider_chain(&self) -> &'static [CliKind] {
        match self {
            Self::SerpResearch => GEMINI_FIRST_CHAIN,
            Self::KeywordChat
            | Self::ArticleDraft
            | Self::SlopEditor
            | Self::SvgDesigner => CLAUDE_FIRST_CHAIN,
            Self::FactExtraction | Self::FactAuditor => CODEX_FIRST_CHAIN,
        }
    }
}

impl fmt::Display for StageRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StageRole {
    type Err = EngineError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "serp_research" => Ok(Self::SerpResearch),
            "keyword_chat" => Ok(Self::KeywordChat),
            "fact_extraction" => Ok(Self::FactExtraction),
            "article_draft" => Ok(Self::ArticleDraft),
            "slop_editor" => Ok(Self::SlopEditor),
            "fact_auditor" => Ok(Self::FactAuditor),
            "svg_designer" => Ok(Self::SvgDesigner),
            other => Err(EngineError::Validation(format!(
                "invalid stage role: {other}"
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliRequest {
    pub role: StageRole,
    pub prompt: String,
    pub allow_web_search: bool,
    pub timeout: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CliResponse {
    pub provider: CliKind,
    pub text: String,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
pub enum CliStreamEvent {
    Token(String),
    RawLine(String),
    Done(CliResponse),
}

#[async_trait]
pub trait CliRunner: Send + Sync {
    async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError>;

    async fn stream(
        &self,
        req: CliRequest,
        tx: mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError>;

    async fn run_for_provider(
        &self,
        _provider: CliKind,
        req: CliRequest,
    ) -> Result<CliResponse, EngineError> {
        self.run(req).await
    }
}

/// Live-reloadable `CliRunner` wrapper so updating machine settings immediately swaps the active
/// subprocess runner (including custom CLI binary paths and concurrency semaphore) across all
/// existing engine, scheduler, and image provider handles.
pub struct ReloadableCliRunner {
    inner: std::sync::RwLock<Arc<dyn CliRunner>>,
}

impl ReloadableCliRunner {
    pub fn new(initial: Arc<dyn CliRunner>) -> Self {
        Self {
            inner: std::sync::RwLock::new(initial),
        }
    }

    pub fn current(&self) -> Arc<dyn CliRunner> {
        self.inner
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    pub fn replace(&self, next: Arc<dyn CliRunner>) {
        let mut guard = self
            .inner
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = next;
    }
}

#[async_trait]
impl CliRunner for ReloadableCliRunner {
    async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
        let runner = self.current();
        runner.run(req).await
    }

    async fn stream(
        &self,
        req: CliRequest,
        tx: mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError> {
        let runner = self.current();
        runner.stream(req, tx).await
    }

    async fn run_for_provider(
        &self,
        provider: CliKind,
        req: CliRequest,
    ) -> Result<CliResponse, EngineError> {
        let runner = self.current();
        runner.run_for_provider(provider, req).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandLaunchSpec {
    Direct {
        program: PathBuf,
        args: Vec<String>,
    },
    WindowsCmdWrapper {
        cmd_exe: PathBuf,
        prefix_args: Vec<String>,
        raw_command: String,
    },
}

pub fn cli_invocation_args(kind: CliKind, allow_web_search: bool, streaming: bool) -> Vec<String> {
    cli_invocation_args_with_model(kind, allow_web_search, streaming, None)
}

pub fn cli_invocation_args_with_model(
    kind: CliKind,
    allow_web_search: bool,
    streaming: bool,
    model_override: Option<&str>,
) -> Vec<String> {
    let model = model_override.map(str::trim).filter(|m| !m.is_empty());
    match kind {
        CliKind::Claude => {
            let mut args = if streaming {
                vec![
                    "-p".to_string(),
                    "--output-format".to_string(),
                    "stream-json".to_string(),
                    "--verbose".to_string(),
                ]
            } else {
                vec![
                    "-p".to_string(),
                    "--output-format".to_string(),
                    "json".to_string(),
                ]
            };
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if allow_web_search {
                args.push("--allowedTools".to_string());
                args.push("WebSearch,WebFetch".to_string());
            } else {
                args.push("--tools".to_string());
                args.push(String::new());
            }
            args
        }
        CliKind::Codex => {
            let mut args = vec![
                "exec".to_string(),
                "-".to_string(),
                "--skip-git-repo-check".to_string(),
                "--sandbox".to_string(),
                "read-only".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if allow_web_search {
                args.push("--search".to_string());
            }
            args.push("--json".to_string());
            args
        }
        CliKind::Gemini => {
            let mut args = vec![
                "-p".to_string(),
                "Follow instructions from stdin.".to_string(),
                "--output-format".to_string(),
                "json".to_string(),
            ];
            if let Some(m) = model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            args
        }
        CliKind::LocalModel => Vec::new(),
    }
}

fn contains_windows_cmd_metachar(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '"' | '%' | '!' | '&' | '|' | '<' | '>' | '^' | '`' | '\0' | '\r' | '\n'
        )
    })
}

pub fn build_command_launch_spec(
    binary_path: &Path,
    cli_args: &[String],
    is_windows: bool,
) -> Result<CommandLaunchSpec, EngineError> {
    if binary_path.as_os_str().is_empty() {
        return Err(EngineError::Validation(
            "CLI executable path cannot be empty".to_string(),
        ));
    }

    let path_str = binary_path.to_str().ok_or_else(|| {
        EngineError::Validation("CLI executable path is not valid UTF-8".to_string())
    })?;

    if path_str.contains(['\0', '\r', '\n']) {
        return Err(EngineError::Validation(
            "CLI executable path contains control characters".to_string(),
        ));
    }

    let is_cmd_or_bat = is_windows
        && binary_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| {
                ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat")
            });

    if is_cmd_or_bat {
        if contains_windows_cmd_metachar(path_str) {
            return Err(EngineError::Validation(format!(
                "Windows batch CLI path contains unsafe cmd.exe metacharacters: {path_str}"
            )));
        }
        for arg in cli_args {
            if contains_windows_cmd_metachar(arg) {
                return Err(EngineError::Validation(format!(
                    "Windows batch CLI flag contains unsafe cmd.exe metacharacters: {arg}"
                )));
            }
        }

        let mut quoted_tokens = Vec::with_capacity(1 + cli_args.len());
        quoted_tokens.push(format!("\"{path_str}\""));
        for arg in cli_args {
            quoted_tokens.push(format!("\"{arg}\""));
        }
        // Outer quote pair is stripped by `cmd.exe /d /s /c`, preserving quoted executable + static flags.
        let raw_command = format!("\"{}\"", quoted_tokens.join(" "));

        Ok(CommandLaunchSpec::WindowsCmdWrapper {
            cmd_exe: PathBuf::from("cmd.exe"),
            prefix_args: vec!["/d".to_string(), "/s".to_string(), "/c".to_string()],
            raw_command,
        })
    } else {
        Ok(CommandLaunchSpec::Direct {
            program: binary_path.to_path_buf(),
            args: cli_args.to_vec(),
        })
    }
}

pub fn build_augmented_path_dirs(
    existing_path: Option<&OsStr>,
    is_windows: bool,
    home_dir: Option<&Path>,
    appdata_dir: Option<&Path>,
    localappdata_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = existing_path
        .map(std::env::split_paths)
        .into_iter()
        .flatten()
        .filter(|p| !p.as_os_str().is_empty())
        .collect();

    let mut extra = Vec::new();
    if is_windows {
        if let Some(appdata) = appdata_dir {
            extra.push(appdata.join("npm"));
        }
        if let Some(localappdata) = localappdata_dir {
            extra.push(localappdata.join("Programs"));
        }
        if let Some(home) = home_dir {
            extra.push(home.join(".local").join("bin"));
        }
    } else {
        extra.push(PathBuf::from("/opt/homebrew/bin"));
        extra.push(PathBuf::from("/usr/local/bin"));
        if let Some(home) = home_dir {
            extra.push(home.join(".local/bin"));
            extra.push(home.join(".npm-global/bin"));
        }
    }

    for candidate in extra {
        if !dirs.contains(&candidate) {
            dirs.push(candidate);
        }
    }

    dirs
}

fn system_augmented_search_path() -> OsString {
    let existing = std::env::var_os("PATH");
    let home = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from);
    let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
    let localappdata = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

    let dirs = build_augmented_path_dirs(
        existing.as_deref(),
        cfg!(windows),
        home.as_deref(),
        appdata.as_deref(),
        localappdata.as_deref(),
    );

    std::env::join_paths(dirs)
        .unwrap_or_else(|_| existing.unwrap_or_default())
}

pub fn parse_cli_json_output(kind: CliKind, raw_stdout: &str) -> Result<String, EngineError> {
    match kind {
        CliKind::Claude => parse_claude_json_output(raw_stdout),
        CliKind::Codex => parse_codex_jsonl_output(raw_stdout),
        CliKind::Gemini => parse_gemini_json_output(raw_stdout),
        CliKind::LocalModel => Ok(raw_stdout.trim().to_string()),
    }
}

fn parse_claude_json_output(raw_stdout: &str) -> Result<String, EngineError> {
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err(EngineError::External(
            "claude CLI produced empty stdout".to_string(),
        ));
    }

    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        return extract_claude_result_from_value(&val);
    }

    // Fallback for multi-line NDJSON output
    let mut last_result = None;
    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let val: serde_json::Value = serde_json::from_str(line).map_err(|e| {
            EngineError::External(format!("failed to parse claude JSON output: {e}"))
        })?;
        if val.get("type").and_then(|v| v.as_str()) == Some("result") {
            last_result = Some(extract_claude_result_from_value(&val)?);
        }
    }

    last_result.ok_or_else(|| {
        EngineError::External("claude JSON output missing result field".to_string())
    })
}

fn extract_claude_result_from_value(val: &serde_json::Value) -> Result<String, EngineError> {
    match val {
        serde_json::Value::Object(map) => {
            if map.get("is_error").and_then(|v| v.as_bool()) == Some(true) {
                let detail = map
                    .get("result")
                    .and_then(|v| v.as_str())
                    .or_else(|| map.get("error").and_then(|v| v.as_str()))
                    .unwrap_or("unknown claude error");
                return Err(EngineError::External(format!("claude CLI error: {detail}")));
            }
            if let Some(res) = map.get("result").and_then(|v| v.as_str()) {
                return Ok(res.to_string());
            }
            Err(EngineError::External(
                "claude JSON object missing string `result` field".to_string(),
            ))
        }
        serde_json::Value::Array(items) => {
            for item in items.iter().rev() {
                if item.get("type").and_then(|v| v.as_str()) == Some("result") {
                    return extract_claude_result_from_value(item);
                }
            }
            Err(EngineError::External(
                "claude JSON array missing `result` event".to_string(),
            ))
        }
        _ => Err(EngineError::External(
            "unexpected claude JSON root type".to_string(),
        )),
    }
}

fn extract_codex_line_delta_or_message(
    val: &serde_json::Value,
) -> Result<(Option<String>, Option<String>), EngineError> {
    let event_type = val.get("type").and_then(|v| v.as_str());

    if matches!(event_type, Some("error") | Some("turn.failed")) {
        let msg = val
            .get("message")
            .and_then(|v| v.as_str())
            .or_else(|| {
                val.get("error")
                    .and_then(|e| e.get("message"))
                    .and_then(|v| v.as_str())
            })
            .unwrap_or("codex reported failure event");
        return Err(EngineError::External(format!("codex CLI error: {msg}")));
    }

    // Delta shapes
    if event_type == Some("agent_message_delta")
        && let Some(delta) = val.get("delta").and_then(|v| v.as_str())
    {
        return Ok((Some(delta.to_string()), None));
    }
    if event_type == Some("item.delta")
        && val
            .get("item")
            .and_then(|i| i.get("type"))
            .and_then(|v| v.as_str())
            == Some("agent_message")
        && let Some(delta) = val
            .get("delta")
            .and_then(|v| v.as_str())
            .or_else(|| val.get("item").and_then(|i| i.get("delta")).and_then(|v| v.as_str()))
    {
        return Ok((Some(delta.to_string()), None));
    }
    if let Some(nested) = val.get("msg") {
        let nested_type = nested.get("type").and_then(|v| v.as_str());
        if nested_type == Some("agent_message_delta")
            && let Some(delta) = nested.get("delta").and_then(|v| v.as_str())
        {
            return Ok((Some(delta.to_string()), None));
        }
        if nested_type == Some("agent_message")
            && let Some(text) = nested
                .get("message")
                .and_then(|v| v.as_str())
                .or_else(|| nested.get("text").and_then(|v| v.as_str()))
        {
            return Ok((None, Some(text.to_string())));
        }
    }

    // Completed agent_message shapes
    if event_type == Some("item.completed")
        && let Some(item) = val.get("item")
        && item.get("type").and_then(|v| v.as_str()) == Some("agent_message")
    {
        if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
            return Ok((None, Some(text.to_string())));
        }
        if let Some(parts) = item.get("content").and_then(|v| v.as_array()) {
            let joined: String = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|v| v.as_str()))
                .collect();
            if !joined.is_empty() {
                return Ok((None, Some(joined)));
            }
        }
    }

    if event_type == Some("agent_message")
        && let Some(text) = val
            .get("text")
            .and_then(|v| v.as_str())
            .or_else(|| val.get("message").and_then(|v| v.as_str()))
            .or_else(|| val.get("content").and_then(|v| v.as_str()))
    {
        return Ok((None, Some(text.to_string())));
    }

    Ok((None, None))
}

fn parse_codex_jsonl_output(raw_stdout: &str) -> Result<String, EngineError> {
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err(EngineError::External(
            "codex CLI produced empty stdout".to_string(),
        ));
    }

    let mut messages = Vec::new();
    let mut deltas = String::new();

    for line in trimmed.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let val: serde_json::Value = serde_json::from_str(line).map_err(|e| {
            EngineError::External(format!("failed to parse codex JSONL line: {e}"))
        })?;
        let (delta, msg) = extract_codex_line_delta_or_message(&val)?;
        if let Some(d) = delta {
            deltas.push_str(&d);
        }
        if let Some(m) = msg {
            messages.push(m);
        }
    }

    if !messages.is_empty() {
        Ok(messages.concat())
    } else if !deltas.is_empty() {
        Ok(deltas)
    } else {
        Err(EngineError::External(
            "codex JSONL output contained no `agent_message` events".to_string(),
        ))
    }
}

fn gemini_legacy_invocation_args(model_override: Option<&str>) -> Vec<String> {
    let mut args = vec![
        "-p".to_string(),
        "Follow instructions from stdin.".to_string(),
    ];
    if let Some(m) = model_override.map(str::trim).filter(|m| !m.is_empty()) {
        args.push("--model".to_string());
        args.push(m.to_string());
    }
    args
}

fn is_gemini_unsupported_output_format_error(detail: &str) -> bool {
    let lower = detail.to_ascii_lowercase();
    lower.contains("output-format") || lower.contains("outputformat")
}

fn parse_gemini_plain_or_json_output(raw_stdout: &str) -> Result<String, EngineError> {
    if let Ok(parsed) = parse_gemini_json_output(raw_stdout) {
        return Ok(parsed);
    }
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err(EngineError::External(
            "gemini CLI produced empty stdout".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn parse_gemini_json_output(raw_stdout: &str) -> Result<String, EngineError> {
    let trimmed = raw_stdout.trim();
    if trimmed.is_empty() {
        return Err(EngineError::External(
            "gemini CLI produced empty stdout".to_string(),
        ));
    }

    let parsed = serde_json::from_str::<serde_json::Value>(trimmed).or_else(|_| {
        // Gemini CLI occasionally prints status lines before the JSON object on stdout.
        for (idx, ch) in trimmed.char_indices() {
            if ch == '{'
                && let Ok(val) = serde_json::from_str::<serde_json::Value>(&trimmed[idx..])
            {
                return Ok(val);
            }
        }
        Err(EngineError::External(
            "failed to parse gemini JSON envelope".to_string(),
        ))
    })?;

    if let Some(err_val) = parsed.get("error")
        && !err_val.is_null()
    {
        let detail = err_val
            .get("message")
            .and_then(|v| v.as_str())
            .or_else(|| err_val.as_str())
            .unwrap_or("gemini error");
        return Err(EngineError::External(format!("gemini CLI error: {detail}")));
    }

    parsed
        .get("response")
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
        .ok_or_else(|| {
            EngineError::External("gemini JSON envelope missing string `response` field".to_string())
        })
}

async fn kill_process_tree(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    {
        if let Some(pid) = child.id()
            && let Ok(pgid) = i32::try_from(pid)
        {
            // Spawned with `process_group(0)`, so PGID == child PID; `-pgid` kills the entire group.
            unsafe {
                libc::kill(-pgid, libc::SIGKILL);
            }
        }
    }

    #[cfg(windows)]
    {
        if let Some(pid) = child.id() {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            let mut tk = std::process::Command::new("taskkill");
            tk.args(["/F", "/T", "/PID", &pid.to_string()]);
            tk.creation_flags(CREATE_NO_WINDOW);
            let _ = tokio::process::Command::from(tk).output().await;
        }
    }

    let _ = child.kill().await;
    let _ = child.wait().await;
}

#[derive(Debug, Clone)]
pub struct LocalSubprocessRunner {
    semaphore: Arc<Semaphore>,
    max_concurrency: usize,
    path_overrides: HashMap<CliKind, PathBuf>,
    cli_models: HashMap<CliKind, String>,
    preferred_provider: Option<CliKind>,
    local_model: Option<LocalModelConfig>,
    role_overrides: HashMap<StageRole, Vec<CliKind>>,
    search_path_override: Option<OsString>,
    sandbox_dir: PathBuf,
}

impl Default for LocalSubprocessRunner {
    fn default() -> Self {
        Self::new(2, HashMap::new())
    }
}

impl LocalSubprocessRunner {
    pub fn new(max_concurrency: usize, path_overrides: HashMap<CliKind, PathBuf>) -> Self {
        let cap = max_concurrency.max(1);
        Self {
            semaphore: Arc::new(Semaphore::new(cap)),
            max_concurrency: cap,
            path_overrides,
            cli_models: HashMap::new(),
            preferred_provider: None,
            local_model: None,
            role_overrides: HashMap::new(),
            search_path_override: None,
            sandbox_dir: std::env::temp_dir().join("outwriter-sandbox"),
        }
    }

    pub fn from_machine_settings(settings: &MachineSettings) -> Result<Self, EngineError> {
        let max_concurrency = usize::try_from(settings.max_concurrent_clis.max(1)).unwrap_or(2);
        let mut path_overrides = HashMap::new();
        let trimmed = settings.cli_paths_json.trim();
        if !trimmed.is_empty() && trimmed != "{}" {
            let raw_map: HashMap<String, String> = serde_json::from_str(trimmed)?;
            for (k, v) in raw_map {
                let path_val = v.trim();
                if path_val.is_empty() {
                    continue;
                }
                let kind = CliKind::from_str(k.trim())?;
                path_overrides.insert(kind, PathBuf::from(path_val));
            }
        }

        let mut runner = Self::new(max_concurrency, path_overrides);
        let model_raw = settings.model_config_json.trim();
        if !model_raw.is_empty() && model_raw != "{}" {
            let cfg: MachineModelConfig = serde_json::from_str(model_raw)?;
            let pref = cfg.preferred_provider.trim().to_ascii_lowercase();
            if !pref.is_empty() && pref != "auto" {
                runner.preferred_provider = Some(CliKind::from_str(&pref)?);
            }
            for (k, v) in cfg.cli_models {
                let cleaned = validate_model_name(&k, &v)?;
                if cleaned.is_empty() {
                    continue;
                }
                let kind = CliKind::from_str(k.trim())?;
                if kind != CliKind::LocalModel {
                    runner.cli_models.insert(kind, cleaned);
                }
            }
            if cfg.local_model.enabled {
                let base_url = validate_local_model_base_url(&cfg.local_model.base_url)?;
                let model = validate_model_name("local_model", &cfg.local_model.model)?;
                if !model.is_empty() {
                    runner.local_model = Some(LocalModelConfig {
                        enabled: true,
                        base_url,
                        model,
                    });
                }
            }
        }
        Ok(runner)
    }

    pub fn max_concurrency(&self) -> usize {
        self.max_concurrency
    }

    pub fn with_role_overrides(
        mut self,
        role_overrides: HashMap<StageRole, Vec<CliKind>>,
    ) -> Self {
        self.role_overrides = role_overrides;
        self
    }

    pub fn with_search_path(mut self, search_path: OsString) -> Self {
        self.search_path_override = Some(search_path);
        self
    }

    pub fn with_sandbox_dir(mut self, sandbox_dir: PathBuf) -> Self {
        self.sandbox_dir = sandbox_dir;
        self
    }

    pub fn provider_chain_for_role(&self, role: StageRole) -> Vec<CliKind> {
        if let Some(custom) = self.role_overrides.get(&role)
            && !custom.is_empty()
        {
            return custom.clone();
        }
        let mut chain = role.default_provider_chain().to_vec();
        if self.local_model.is_some() {
            chain.push(CliKind::LocalModel);
        }
        if let Some(pref) = self.preferred_provider
            && (pref != CliKind::LocalModel || self.local_model.is_some())
        {
            chain.retain(|k| *k != pref);
            chain.insert(0, pref);
        }
        chain
    }

    fn effective_discovery_path(&self) -> OsString {
        self.search_path_override
            .clone()
            .unwrap_or_else(system_augmented_search_path)
    }

    fn ensure_sandbox_dir(&self) -> Result<&Path, EngineError> {
        std::fs::create_dir_all(&self.sandbox_dir)?;
        Ok(&self.sandbox_dir)
    }

    pub fn resolve_binary(&self, kind: CliKind) -> Result<PathBuf, EngineError> {
        let cwd = self.ensure_sandbox_dir()?;
        let discovery_path = self.effective_discovery_path();

        if let Some(override_path) = self.path_overrides.get(&kind)
            && !override_path.as_os_str().is_empty()
        {
            if override_path.is_file() {
                return Ok(override_path.clone());
            }
            if override_path.components().count() == 1
                && let Ok(resolved) =
                    which::which_in(override_path, Some(&discovery_path), cwd)
            {
                return Ok(resolved);
            }
            return Err(EngineError::NotFound(format!(
                "configured {kind} binary path does not exist: {}",
                override_path.display()
            )));
        }

        which::which_in(kind.binary_name(), Some(&discovery_path), cwd).map_err(|e| {
            EngineError::NotFound(format!(
                "{kind} CLI binary not found in augmented PATH: {e}"
            ))
        })
    }

    pub fn doctor(&self) -> ProviderDoctor {
        ProviderDoctor::new(self.clone())
    }

    fn spawn_configured_child(
        &self,
        binary_path: &Path,
        args: &[String],
        pipe_stdin: bool,
    ) -> Result<tokio::process::Child, EngineError> {
        let sandbox_dir = self.ensure_sandbox_dir()?;
        let spec = build_command_launch_spec(binary_path, args, cfg!(windows))?;

        let mut std_cmd = match spec {
            CommandLaunchSpec::Direct { program, args } => {
                let mut c = std::process::Command::new(program);
                c.args(args);
                c
            }
            CommandLaunchSpec::WindowsCmdWrapper {
                cmd_exe,
                prefix_args,
                raw_command,
            } => {
                let mut c = std::process::Command::new(cmd_exe);
                c.args(prefix_args);
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    c.raw_arg(raw_command);
                }
                #[cfg(not(windows))]
                {
                    c.arg(raw_command);
                }
                c
            }
        };

        std_cmd.current_dir(sandbox_dir);
        std_cmd.env("PATH", system_augmented_search_path());
        std_cmd.stdin(if pipe_stdin {
            Stdio::piped()
        } else {
            Stdio::null()
        });
        std_cmd.stdout(Stdio::piped());
        std_cmd.stderr(Stdio::piped());

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            std_cmd.process_group(0);
        }

        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            std_cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }

        let mut cmd = tokio::process::Command::from(std_cmd);
        cmd.kill_on_drop(true);
        let child = cmd.spawn()?;
        Ok(child)
    }

    async fn execute_local_model_run(&self, req: &CliRequest) -> Result<CliResponse, EngineError> {
        let cfg = self.local_model.as_ref().ok_or_else(|| {
            EngineError::NotFound("local_model server is not enabled or has no model configured".to_string())
        })?;
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| EngineError::External("CLI concurrency semaphore closed".to_string()))?;

        let started = Instant::now();
        let client = build_local_model_http_client(&cfg.base_url);
        let endpoint = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let payload = serde_json::json!({
            "model": cfg.model,
            "messages": [
                { "role": "user", "content": req.prompt }
            ],
            "stream": false
        });

        let mut http_req = client.post(&endpoint).json(&payload).timeout(req.timeout);
        if let Ok(key) = std::env::var("OUTWRITER_LOCAL_MODEL_API_KEY")
            && !key.trim().is_empty()
        {
            http_req = http_req.bearer_auth(key.trim());
        }

        let resp = http_req.send().await.map_err(|e| {
            EngineError::External(format!("local_model request failed ({endpoint}): {e}"))
        })?;
        let status = resp.status();
        let body = resp.text().await.map_err(|e| {
            EngineError::External(format!("failed reading local_model response: {e}"))
        })?;
        if !status.is_success() {
            return Err(EngineError::External(format!(
                "local_model HTTP {status}: {body}"
            )));
        }

        let parsed: serde_json::Value = serde_json::from_str(&body).map_err(|e| {
            EngineError::External(format!("invalid JSON from local_model endpoint: {e}"))
        })?;
        let content = parsed
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                EngineError::External(
                    "local_model response missing choices[0].message.content".to_string(),
                )
            })?
            .to_string();

        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        Ok(CliResponse {
            provider: CliKind::LocalModel,
            text: content,
            duration_ms,
        })
    }

    async fn execute_local_model_stream(
        &self,
        req: &CliRequest,
        tx: &mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError> {
        let resp = self.execute_local_model_run(req).await?;
        let _ = tx.send(CliStreamEvent::Token(resp.text.clone())).await;
        let _ = tx.send(CliStreamEvent::Done(resp.clone())).await;
        Ok(resp)
    }

    async fn execute_single_run(
        &self,
        provider: CliKind,
        req: &CliRequest,
    ) -> Result<CliResponse, EngineError> {
        if provider == CliKind::LocalModel {
            return self.execute_local_model_run(req).await;
        }
        let model_override = self.cli_models.get(&provider).map(String::as_str);
        let args =
            cli_invocation_args_with_model(provider, req.allow_web_search, false, model_override);
        match self
            .execute_single_run_with_args(provider, req, &args, false)
            .await
        {
            Ok(resp) => Ok(resp),
            Err(EngineError::External(ref msg))
                if provider == CliKind::Gemini
                    && is_gemini_unsupported_output_format_error(msg) =>
            {
                let legacy_args = gemini_legacy_invocation_args(model_override);
                self.execute_single_run_with_args(provider, req, &legacy_args, true)
                    .await
            }
            Err(err) => Err(err),
        }
    }

    async fn execute_single_run_with_args(
        &self,
        provider: CliKind,
        req: &CliRequest,
        args: &[String],
        allow_plain_gemini: bool,
    ) -> Result<CliResponse, EngineError> {
        let binary_path = self.resolve_binary(provider)?;
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| EngineError::External("CLI concurrency semaphore closed".to_string()))?;

        let started = Instant::now();
        let mut child = self.spawn_configured_child(&binary_path, args, true)?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stdin".to_string()))?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stdout".to_string()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stderr".to_string()))?;

        let prompt_bytes = req.prompt.as_bytes();

        let io_and_wait = async {
            let write_fut = async move {
                let res = stdin.write_all(prompt_bytes).await;
                let flush_res = stdin.flush().await;
                // Explicitly drop stdin so the child sees EOF immediately.
                drop(stdin);
                match res.and(flush_res) {
                    Ok(()) => Ok(()),
                    // Ignore BrokenPipe if the CLI exited early so exit status & stderr are surfaced cleanly.
                    Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
                    Err(e) => Err(e),
                }
            };
            let stdout_fut = async {
                let mut buf = Vec::new();
                stdout.read_to_end(&mut buf).await?;
                Ok::<Vec<u8>, std::io::Error>(buf)
            };
            let stderr_fut = async {
                let mut buf = Vec::new();
                stderr.read_to_end(&mut buf).await?;
                Ok::<Vec<u8>, std::io::Error>(buf)
            };

            let (write_res, stdout_res, stderr_res) =
                tokio::join!(write_fut, stdout_fut, stderr_fut);
            write_res?;
            let out_bytes = stdout_res?;
            let err_bytes = stderr_res?;
            let status = child.wait().await?;
            Ok::<(std::process::ExitStatus, Vec<u8>, Vec<u8>), std::io::Error>((
                status, out_bytes, err_bytes,
            ))
        };

        let (status, out_bytes, err_bytes) = match tokio::time::timeout(req.timeout, io_and_wait)
            .await
        {
            Ok(Ok(tuple)) => tuple,
            Ok(Err(io_err)) => {
                kill_process_tree(&mut child).await;
                return Err(EngineError::Io(io_err));
            }
            Err(_elapsed) => {
                kill_process_tree(&mut child).await;
                return Err(EngineError::External(format!(
                    "{provider} CLI timed out after {}ms",
                    req.timeout.as_millis()
                )));
            }
        };

        let stdout_str = String::from_utf8_lossy(&out_bytes);
        let stderr_str = String::from_utf8_lossy(&err_bytes);

        if !status.success() {
            let code_desc = status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".to_string());
            let detail = if !stderr_str.trim().is_empty() {
                stderr_str.trim()
            } else {
                stdout_str.trim()
            };
            return Err(EngineError::External(format!(
                "{provider} CLI exited with status {code_desc}: {detail}"
            )));
        }

        let text = if provider == CliKind::Gemini && allow_plain_gemini {
            parse_gemini_plain_or_json_output(&stdout_str)?
        } else {
            parse_cli_json_output(provider, &stdout_str)?
        };
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

        Ok(CliResponse {
            provider,
            text,
            duration_ms,
        })
    }

    async fn execute_single_stream(
        &self,
        provider: CliKind,
        req: &CliRequest,
        tx: &mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError> {
        if provider == CliKind::LocalModel {
            return self.execute_local_model_stream(req, tx).await;
        }
        let model_override = self.cli_models.get(&provider).map(String::as_str);
        let args =
            cli_invocation_args_with_model(provider, req.allow_web_search, true, model_override);
        match self
            .execute_single_stream_with_args(provider, req, tx, &args, false)
            .await
        {
            Ok(resp) => Ok(resp),
            Err(EngineError::External(ref msg))
                if provider == CliKind::Gemini
                    && is_gemini_unsupported_output_format_error(msg) =>
            {
                let legacy_args = gemini_legacy_invocation_args(model_override);
                self.execute_single_stream_with_args(provider, req, tx, &legacy_args, true)
                    .await
            }
            Err(err) => Err(err),
        }
    }

    async fn execute_single_stream_with_args(
        &self,
        provider: CliKind,
        req: &CliRequest,
        tx: &mpsc::Sender<CliStreamEvent>,
        args: &[String],
        allow_plain_gemini: bool,
    ) -> Result<CliResponse, EngineError> {
        let binary_path = self.resolve_binary(provider)?;
        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| EngineError::External("CLI concurrency semaphore closed".to_string()))?;

        let started = Instant::now();
        let mut child = self.spawn_configured_child(&binary_path, args, true)?;

        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stdout".to_string()))?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| EngineError::External("failed to capture child stderr".to_string()))?;

        let prompt_bytes = req.prompt.as_bytes();

        let stream_and_wait = async {
            let write_fut = async move {
                let res = stdin.write_all(prompt_bytes).await;
                let flush_res = stdin.flush().await;
                drop(stdin);
                match res.and(flush_res) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == ErrorKind::BrokenPipe => Ok(()),
                    Err(e) => Err(e),
                }
            };

            let stderr_fut = async {
                let mut buf = Vec::new();
                stderr.read_to_end(&mut buf).await?;
                Ok::<Vec<u8>, std::io::Error>(buf)
            };

            let stdout_fut = async {
                let mut reader = BufReader::new(stdout).lines();
                let mut all_lines = Vec::new();
                let mut accumulated_text = String::new();
                let mut final_result: Option<String> = None;
                let mut saw_deltas = false;
                let mut saw_json_event = false;

                while let Some(line) = reader.next_line().await? {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let _ = tx.send(CliStreamEvent::RawLine(line.clone())).await;
                    all_lines.push(line.clone());

                    if provider == CliKind::Gemini {
                        continue;
                    }

                    let val: serde_json::Value = serde_json::from_str(trimmed).map_err(|e| {
                        EngineError::External(format!(
                            "failed to parse {provider} stream JSON line: {e}"
                        ))
                    })?;
                    saw_json_event = true;

                    match provider {
                        CliKind::Claude => {
                            process_claude_stream_value(
                                &val,
                                &mut saw_deltas,
                                &mut accumulated_text,
                                &mut final_result,
                                tx,
                            )
                            .await?;
                        }
                        CliKind::Codex => {
                            let (delta, msg) = extract_codex_line_delta_or_message(&val)?;
                            if let Some(d) = delta
                                && !d.is_empty()
                            {
                                saw_deltas = true;
                                accumulated_text.push_str(&d);
                                let _ = tx.send(CliStreamEvent::Token(d)).await;
                            }
                            if let Some(m) = msg
                                && !m.is_empty()
                                && !saw_deltas
                            {
                                accumulated_text.push_str(&m);
                                let _ = tx.send(CliStreamEvent::Token(m)).await;
                            }
                        }
                        CliKind::Gemini | CliKind::LocalModel => {}
                    }
                }

                Ok::<(Vec<String>, String, Option<String>, bool), EngineError>((
                    all_lines,
                    accumulated_text,
                    final_result,
                    saw_json_event,
                ))
            };

            let (write_res, stdout_res, stderr_res) =
                tokio::join!(write_fut, stdout_fut, stderr_fut);
            write_res.map_err(EngineError::Io)?;
            let stream_state = stdout_res?;
            let err_bytes = stderr_res.map_err(EngineError::Io)?;
            let status = child.wait().await.map_err(EngineError::Io)?;
            Ok::<_, EngineError>((status, stream_state, err_bytes))
        };

        let (status, (all_lines, accumulated_text, final_result, saw_json_event), err_bytes) =
            match tokio::time::timeout(req.timeout, stream_and_wait).await {
                Ok(Ok(tuple)) => tuple,
                Ok(Err(err)) => {
                    kill_process_tree(&mut child).await;
                    return Err(err);
                }
                Err(_elapsed) => {
                    kill_process_tree(&mut child).await;
                    return Err(EngineError::External(format!(
                        "{provider} CLI stream timed out after {}ms",
                        req.timeout.as_millis()
                    )));
                }
            };

        let stderr_str = String::from_utf8_lossy(&err_bytes);
        if !status.success() {
            let code_desc = status
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "signal".to_string());
            let fallback_stdout = all_lines.join("\n");
            let detail = if !stderr_str.trim().is_empty() {
                stderr_str.trim()
            } else {
                fallback_stdout.trim()
            };
            return Err(EngineError::External(format!(
                "{provider} CLI stream exited with status {code_desc}: {detail}",
            )));
        }

        let text = if provider == CliKind::Gemini {
            let joined = all_lines.join("\n");
            let parsed = if allow_plain_gemini {
                parse_gemini_plain_or_json_output(&joined)?
            } else {
                parse_gemini_json_output(&joined)?
            };
            if !parsed.is_empty() {
                let _ = tx.send(CliStreamEvent::Token(parsed.clone())).await;
            }
            parsed
        } else {
            if !saw_json_event {
                return Err(EngineError::External(format!(
                    "{provider} CLI stream produced no JSON events"
                )));
            }
            if let Some(res) = final_result {
                res
            } else if !accumulated_text.is_empty() {
                accumulated_text
            } else {
                return Err(EngineError::External(format!(
                    "{provider} CLI stream produced no assistant text"
                )));
            }
        };

        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let response = CliResponse {
            provider,
            text,
            duration_ms,
        };
        let _ = tx.send(CliStreamEvent::Done(response.clone())).await;
        Ok(response)
    }
}

async fn process_claude_stream_value(
    val: &serde_json::Value,
    saw_deltas: &mut bool,
    accumulated_text: &mut String,
    final_result: &mut Option<String>,
    tx: &mpsc::Sender<CliStreamEvent>,
) -> Result<(), EngineError> {
    let event_type = val.get("type").and_then(|v| v.as_str());

    // Incremental stream_event / content_block_delta
    let delta_obj = if event_type == Some("stream_event") {
        val.get("event").and_then(|e| e.get("delta"))
    } else if event_type == Some("content_block_delta") {
        val.get("delta")
    } else {
        None
    };

    if let Some(delta) = delta_obj
        && delta.get("type").and_then(|v| v.as_str()) == Some("text_delta")
        && let Some(chunk) = delta.get("text").and_then(|v| v.as_str())
        && !chunk.is_empty()
    {
        *saw_deltas = true;
        accumulated_text.push_str(chunk);
        let _ = tx.send(CliStreamEvent::Token(chunk.to_string())).await;
        return Ok(());
    }

    // Assistant message block fallback when partial stream deltas were not emitted
    if event_type == Some("assistant")
        && !*saw_deltas
        && let Some(blocks) = val
            .get("message")
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_array())
    {
        for block in blocks {
            if block.get("type").and_then(|v| v.as_str()) == Some("text")
                && let Some(t) = block.get("text").and_then(|v| v.as_str())
                && !t.is_empty()
            {
                accumulated_text.push_str(t);
                let _ = tx.send(CliStreamEvent::Token(t.to_string())).await;
            }
        }
        return Ok(());
    }

    if event_type == Some("result") {
        let res = extract_claude_result_from_value(val)?;
        if !*saw_deltas && accumulated_text.is_empty() && !res.is_empty() {
            let _ = tx.send(CliStreamEvent::Token(res.clone())).await;
        }
        *final_result = Some(res);
    }

    Ok(())
}

#[async_trait]
impl CliRunner for LocalSubprocessRunner {
    async fn run(&self, req: CliRequest) -> Result<CliResponse, EngineError> {
        let chain = self.provider_chain_for_role(req.role);
        let mut errors = Vec::with_capacity(chain.len());

        for provider in chain {
            match self.execute_single_run(provider, &req).await {
                Ok(resp) => return Ok(resp),
                Err(err) => errors.push(format!("{provider}: {err}")),
            }
        }

        Err(EngineError::External(format!(
            "all CLI providers failed for role {}: {}",
            req.role,
            errors.join("; ")
        )))
    }

    async fn stream(
        &self,
        req: CliRequest,
        tx: mpsc::Sender<CliStreamEvent>,
    ) -> Result<CliResponse, EngineError> {
        let chain = self.provider_chain_for_role(req.role);
        let mut errors = Vec::with_capacity(chain.len());

        for provider in chain {
            match self.execute_single_stream(provider, &req, &tx).await {
                Ok(resp) => return Ok(resp),
                Err(err) => errors.push(format!("{provider}: {err}")),
            }
        }

        Err(EngineError::External(format!(
            "all CLI providers failed during stream for role {}: {}",
            req.role,
            errors.join("; ")
        )))
    }

    async fn run_for_provider(
        &self,
        provider: CliKind,
        req: CliRequest,
    ) -> Result<CliResponse, EngineError> {
        self.execute_single_run(provider, &req).await
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderHealth {
    pub provider: CliKind,
    pub available: bool,
    pub ready: bool,
    pub binary_path: Option<PathBuf>,
    pub version: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ProviderDoctor {
    runner: LocalSubprocessRunner,
    probe_timeout: Duration,
    run_readiness_probe: bool,
}

impl ProviderDoctor {
    pub fn new(runner: LocalSubprocessRunner) -> Self {
        Self {
            runner,
            probe_timeout: Duration::from_secs(5),
            run_readiness_probe: false,
        }
    }

    pub fn with_probe_timeout(mut self, timeout: Duration) -> Self {
        self.probe_timeout = timeout;
        self
    }

    pub fn with_readiness_probe(mut self, enabled: bool) -> Self {
        self.run_readiness_probe = enabled;
        self
    }

    pub async fn diagnose(&self) -> Vec<ProviderHealth> {
        let (claude, codex, gemini) = tokio::join!(
            self.diagnose_one(CliKind::Claude),
            self.diagnose_one(CliKind::Codex),
            self.diagnose_one(CliKind::Gemini),
        );
        vec![claude, codex, gemini]
    }

    async fn diagnose_one(&self, kind: CliKind) -> ProviderHealth {
        let binary_path = match self.runner.resolve_binary(kind) {
            Ok(path) => path,
            Err(err) => {
                return ProviderHealth {
                    provider: kind,
                    available: false,
                    ready: false,
                    binary_path: None,
                    version: None,
                    error: Some(err.to_string()),
                };
            }
        };

        let version_args = vec!["--version".to_string()];
        let mut child = match self
            .runner
            .spawn_configured_child(&binary_path, &version_args, false)
        {
            Ok(c) => c,
            Err(err) => {
                return ProviderHealth {
                    provider: kind,
                    available: true,
                    ready: false,
                    binary_path: Some(binary_path),
                    version: None,
                    error: Some(format!("failed to spawn --version probe: {err}")),
                };
            }
        };

        let mut stdout = match child.stdout.take() {
            Some(s) => s,
            None => {
                kill_process_tree(&mut child).await;
                return ProviderHealth {
                    provider: kind,
                    available: true,
                    ready: false,
                    binary_path: Some(binary_path),
                    version: None,
                    error: Some("failed to capture stdout on --version probe".to_string()),
                };
            }
        };
        let mut stderr = match child.stderr.take() {
            Some(s) => s,
            None => {
                kill_process_tree(&mut child).await;
                return ProviderHealth {
                    provider: kind,
                    available: true,
                    ready: false,
                    binary_path: Some(binary_path),
                    version: None,
                    error: Some("failed to capture stderr on --version probe".to_string()),
                };
            }
        };

        let probe_fut = async {
            let out_fut = async {
                let mut b = Vec::new();
                stdout.read_to_end(&mut b).await?;
                Ok::<Vec<u8>, std::io::Error>(b)
            };
            let err_fut = async {
                let mut b = Vec::new();
                stderr.read_to_end(&mut b).await?;
                Ok::<Vec<u8>, std::io::Error>(b)
            };
            let (out_res, err_res) = tokio::join!(out_fut, err_fut);
            let out_bytes = out_res?;
            let err_bytes = err_res?;
            let status = child.wait().await?;
            Ok::<_, std::io::Error>((status, out_bytes, err_bytes))
        };

        let (status, out_bytes, err_bytes) =
            match tokio::time::timeout(self.probe_timeout, probe_fut).await {
                Ok(Ok(res)) => res,
                Ok(Err(io_err)) => {
                    kill_process_tree(&mut child).await;
                    return ProviderHealth {
                        provider: kind,
                        available: true,
                        ready: false,
                        binary_path: Some(binary_path),
                        version: None,
                        error: Some(format!("I/O error during --version probe: {io_err}")),
                    };
                }
                Err(_) => {
                    kill_process_tree(&mut child).await;
                    return ProviderHealth {
                        provider: kind,
                        available: true,
                        ready: false,
                        binary_path: Some(binary_path),
                        version: None,
                        error: Some(format!(
                            "{kind} --version probe timed out after {}ms",
                            self.probe_timeout.as_millis()
                        )),
                    };
                }
            };

        let out_str = String::from_utf8_lossy(&out_bytes);
        let err_str = String::from_utf8_lossy(&err_bytes);

        if !status.success() {
            let detail = if !err_str.trim().is_empty() {
                err_str.trim().to_string()
            } else {
                out_str.trim().to_string()
            };
            return ProviderHealth {
                provider: kind,
                available: true,
                ready: false,
                binary_path: Some(binary_path),
                version: None,
                error: Some(format!("{kind} --version failed: {detail}")),
            };
        }

        let version = out_str
            .lines()
            .chain(err_str.lines())
            .map(str::trim)
            .find(|l| !l.is_empty())
            .map(ToString::to_string);

        if self.run_readiness_probe {
            let probe_req = CliRequest {
                role: StageRole::FactExtraction,
                prompt: "Reply with OK.".to_string(),
                allow_web_search: false,
                timeout: self.probe_timeout,
            };
            if let Err(err) = self.runner.run_for_provider(kind, probe_req).await {
                return ProviderHealth {
                    provider: kind,
                    available: true,
                    ready: false,
                    binary_path: Some(binary_path),
                    version,
                    error: Some(err.to_string()),
                };
            }
        }

        ProviderHealth {
            provider: kind,
            available: true,
            ready: true,
            binary_path: Some(binary_path),
            version,
            error: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_mock_script(
        dir: &Path,
        base_name: &str,
        unix_body: &str,
        windows_body: &str,
    ) -> PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = windows_body;
            let path = dir.join(format!("{base_name}.sh"));
            std::fs::write(&path, format!("#!/bin/sh\nset -e\n{unix_body}\n")).unwrap();
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
            path
        }
        #[cfg(windows)]
        {
            let _ = unix_body;
            let path = dir.join(format!("{base_name}.cmd"));
            std::fs::write(&path, format!("@echo off\r\n{windows_body}\r\n")).unwrap();
            path
        }
    }

    fn write_named_binary_script(
        dir: &Path,
        binary_name: &str,
        unix_body: &str,
        windows_body: &str,
    ) -> PathBuf {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = windows_body;
            let path = dir.join(binary_name);
            std::fs::write(&path, format!("#!/bin/sh\nset -e\n{unix_body}\n")).unwrap();
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
            path
        }
        #[cfg(windows)]
        {
            let _ = unix_body;
            let path = dir.join(format!("{binary_name}.cmd"));
            std::fs::write(&path, format!("@echo off\r\n{windows_body}\r\n")).unwrap();
            path
        }
    }

    fn write_echo_mock_for_provider(dir: &Path, kind: CliKind) -> PathBuf {
        let unix_body = match kind {
            CliKind::Claude => {
                r#"if [ "$1" = "--version" ]; then
  echo "claude 1.0.24 (Claude Code)"
  exit 0
fi
python3 -c 'import json, sys; data = sys.stdin.read(); print(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": data}))'"#
            }
            CliKind::Codex => {
                r#"if [ "$1" = "--version" ]; then
  echo "codex-cli 0.42.0"
  exit 0
fi
python3 -c 'import json, sys; data = sys.stdin.read(); print(json.dumps({"type": "thread.started", "thread_id": "t1"})); print(json.dumps({"type": "item.completed", "item": {"id": "msg_1", "type": "agent_message", "text": data}}))'"#
            }
            CliKind::Gemini => {
                r#"if [ "$1" = "--version" ]; then
  echo "gemini 0.9.1"
  exit 0
fi
python3 -c 'import json, sys; data = sys.stdin.read(); print(json.dumps({"response": data, "stats": {}}))'"#
            }
            CliKind::LocalModel => "cat",
        };

        let windows_body = match kind {
            CliKind::Claude => {
                r#"if "%~1"=="--version" (
  echo claude 1.0.24 (Claude Code)
  exit /b 0
)
powershell.exe -NoProfile -NonInteractive -Command "$s = [Console]::In.ReadToEnd(); @{ type = 'result'; subtype = 'success'; is_error = $false; result = $s } | ConvertTo-Json -Compress""#
            }
            CliKind::Codex => {
                r#"if "%~1"=="--version" (
  echo codex-cli 0.42.0
  exit /b 0
)
powershell.exe -NoProfile -NonInteractive -Command "$s = [Console]::In.ReadToEnd(); @{ type = 'thread.started'; thread_id = 't1' } | ConvertTo-Json -Compress; @{ type = 'item.completed'; item = @{ id = 'msg_1'; type = 'agent_message'; text = $s } } | ConvertTo-Json -Compress""#
            }
            CliKind::Gemini => {
                r#"if "%~1"=="--version" (
  echo gemini 0.9.1
  exit /b 0
)
powershell.exe -NoProfile -NonInteractive -Command "$s = [Console]::In.ReadToEnd(); @{ response = $s } | ConvertTo-Json -Compress""#
            }
            CliKind::LocalModel => "more",
        };

        write_mock_script(dir, kind.as_str(), unix_body, windows_body)
    }

    fn test_runner_with_missing_gemini_and_mock_codex(tmp: &TempDir) -> LocalSubprocessRunner {
        let codex_mock = write_echo_mock_for_provider(tmp.path(), CliKind::Codex);
        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Gemini, tmp.path().join("missing-gemini-binary"));
        overrides.insert(CliKind::Codex, codex_mock);
        overrides.insert(CliKind::Claude, tmp.path().join("missing-claude-binary"));
        LocalSubprocessRunner::new(2, overrides)
            .with_sandbox_dir(tmp.path().join("outwriter-sandbox"))
    }

    #[tokio::test]
    async fn pipes_40kb_prompt_with_metacharacters_over_stdin_and_falls_back_on_missing_primary() {
        let tmp = tempfile::tempdir().unwrap();
        let payload = "quote\" & %PATH% \\ backslash \n".repeat(1600); // > 40 KB
        assert!(payload.len() > 40 * 1024);

        let runner = test_runner_with_missing_gemini_and_mock_codex(&tmp);
        let res = runner
            .run(CliRequest {
                role: StageRole::SerpResearch, // default chain: gemini -> codex -> claude
                prompt: payload.clone(),
                allow_web_search: true,
                timeout: Duration::from_secs(10),
            })
            .await
            .unwrap();

        assert_eq!(res.provider, CliKind::Codex);
        assert_eq!(res.text, payload);
    }

    #[tokio::test]
    async fn falls_back_across_role_chains_on_nonzero_exit_and_malformed_json_and_honors_role_overrides()
    {
        assert_eq!(
            StageRole::SerpResearch.default_provider_chain(),
            &[CliKind::Gemini, CliKind::Codex, CliKind::Claude]
        );
        for role in [
            StageRole::KeywordChat,
            StageRole::ArticleDraft,
            StageRole::SlopEditor,
            StageRole::SvgDesigner,
        ] {
            assert_eq!(
                role.default_provider_chain(),
                &[CliKind::Claude, CliKind::Codex, CliKind::Gemini]
            );
        }
        for role in [StageRole::FactExtraction, StageRole::FactAuditor] {
            assert_eq!(
                role.default_provider_chain(),
                &[CliKind::Codex, CliKind::Claude, CliKind::Gemini]
            );
        }

        let tmp = tempfile::tempdir().unwrap();
        let failing_claude = write_mock_script(
            tmp.path(),
            "claude_fail",
            "cat >/dev/null\necho 'not logged in' >&2\nexit 1",
            "more >nul\r\necho not logged in 1>&2\r\nexit /b 1",
        );
        let malformed_codex = write_mock_script(
            tmp.path(),
            "codex_bad",
            "cat >/dev/null\necho '<<<not-valid-json>>>'",
            "more >nul\r\necho ^^^not-valid-json^^^",
        );
        let working_gemini = write_echo_mock_for_provider(tmp.path(), CliKind::Gemini);

        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, failing_claude);
        overrides.insert(CliKind::Codex, malformed_codex);
        overrides.insert(CliKind::Gemini, working_gemini);

        let runner = LocalSubprocessRunner::new(2, overrides)
            .with_sandbox_dir(tmp.path().join("outwriter-sandbox"));

        let res = runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: "Draft the article".to_string(),
                allow_web_search: false,
                timeout: Duration::from_secs(10),
            })
            .await
            .unwrap();
        assert_eq!(res.provider, CliKind::Gemini);
        assert_eq!(res.text, "Draft the article");

        let mut role_overrides = HashMap::new();
        role_overrides.insert(StageRole::ArticleDraft, vec![CliKind::Claude, CliKind::Codex]);
        let restricted = runner.with_role_overrides(role_overrides);
        let err = restricted
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: "Draft".to_string(),
                allow_web_search: false,
                timeout: Duration::from_secs(10),
            })
            .await
            .unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("claude"), "expected claude failure in {msg}");
        assert!(msg.contains("codex"), "expected codex failure in {msg}");
    }

    #[tokio::test]
    async fn verifies_exact_cli_args_no_yolo_and_sandbox_cwd() {
        assert_eq!(
            cli_invocation_args(CliKind::Claude, false, false),
            vec!["-p", "--output-format", "json", "--tools", ""]
        );
        assert_eq!(
            cli_invocation_args(CliKind::Claude, true, false),
            vec![
                "-p",
                "--output-format",
                "json",
                "--allowedTools",
                "WebSearch,WebFetch"
            ]
        );
        assert_eq!(
            cli_invocation_args(CliKind::Claude, false, true),
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--tools",
                ""
            ]
        );
        assert_eq!(
            cli_invocation_args(CliKind::Codex, false, false),
            vec![
                "exec",
                "-",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--json"
            ]
        );
        assert_eq!(
            cli_invocation_args(CliKind::Codex, true, false),
            vec![
                "exec",
                "-",
                "--skip-git-repo-check",
                "--sandbox",
                "read-only",
                "--search",
                "--json"
            ]
        );
        let gemini_args = cli_invocation_args(CliKind::Gemini, true, false);
        assert_eq!(
            gemini_args,
            vec![
                "-p",
                "Follow instructions from stdin.",
                "--output-format",
                "json"
            ]
        );
        assert!(!gemini_args.iter().any(|a| a.contains("yolo")));

        let tmp = tempfile::tempdir().unwrap();
        let inspector = write_mock_script(
            tmp.path(),
            "claude_inspect",
            r#"python3 -c 'import json, os, sys; _ = sys.stdin.read(); print(json.dumps({"type": "result", "is_error": False, "result": json.dumps({"cwd": os.getcwd(), "args": sys.argv[1:]})}))' "$@""#,
            r#"powershell.exe -NoProfile -NonInteractive -Command "$null = [Console]::In.ReadToEnd(); $info = @{ cwd = (Get-Location).Path; args = $args } | ConvertTo-Json -Compress; @{ type = 'result'; is_error = $false; result = $info } | ConvertTo-Json -Compress" %*"#,
        );
        let sandbox_dir = tmp.path().join("outwriter-sandbox");
        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, inspector);
        let runner = LocalSubprocessRunner::new(2, overrides).with_sandbox_dir(sandbox_dir.clone());

        let res = runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: "hello".to_string(),
                allow_web_search: false,
                timeout: Duration::from_secs(10),
            })
            .await
            .unwrap();

        let inspected: serde_json::Value = serde_json::from_str(&res.text).unwrap();
        let actual_cwd = PathBuf::from(inspected["cwd"].as_str().unwrap());
        assert_eq!(
            actual_cwd.canonicalize().unwrap(),
            sandbox_dir.canonicalize().unwrap()
        );
        assert_eq!(
            inspected["args"],
            serde_json::json!(["-p", "--output-format", "json", "--tools", ""])
        );
    }

    #[tokio::test]
    async fn enforces_max_concurrency_cap_of_two() {
        let tmp = tempfile::tempdir().unwrap();
        let active_dir = tmp.path().join("active");
        std::fs::create_dir_all(&active_dir).unwrap();
        let log_file = tmp.path().join("counts.log");

        let active_dir_str = active_dir.to_string_lossy();
        let log_file_str = log_file.to_string_lossy();

        let unix_body = format!(
            r#"cat >/dev/null
marker="{active_dir_str}/$$"
touch "$marker"
count=$(ls -1 "{active_dir_str}" | wc -l | tr -d ' ')
echo "$count" >> "{log_file_str}"
sleep 0.2
rm -f "$marker"
echo '{{"type":"result","is_error":false,"result":"ok"}}'"#
        );
        let windows_body = format!(
            r#"powershell.exe -NoProfile -NonInteractive -Command "$null = [Console]::In.ReadToEnd(); $m = Join-Path '{active_dir_str}' $PID; New-Item -ItemType File -Path $m -Force | Out-Null; $c = (Get-ChildItem '{active_dir_str}').Count; Add-Content -Path '{log_file_str}' -Value $c; Start-Sleep -Milliseconds 200; Remove-Item $m -Force; '@{{ type = ''result''; is_error = $false; result = ''ok'' }}'""#
        );

        let claude_mock = write_mock_script(tmp.path(), "claude_conc", &unix_body, &windows_body);
        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, claude_mock);

        let runner = Arc::new(
            LocalSubprocessRunner::new(2, overrides)
                .with_sandbox_dir(tmp.path().join("outwriter-sandbox")),
        );

        let mut handles = Vec::new();
        for i in 0..5 {
            let r = runner.clone();
            handles.push(tokio::spawn(async move {
                r.run(CliRequest {
                    role: StageRole::ArticleDraft,
                    prompt: format!("job-{i}"),
                    allow_web_search: false,
                    timeout: Duration::from_secs(10),
                })
                .await
                .unwrap()
            }));
        }
        for h in handles {
            let resp = h.await.unwrap();
            assert_eq!(resp.text, "ok");
        }

        let observed: Vec<usize> = std::fs::read_to_string(&log_file)
            .unwrap()
            .lines()
            .filter_map(|l| l.trim().parse::<usize>().ok())
            .collect();
        assert_eq!(observed.len(), 5);
        let peak = *observed.iter().max().unwrap();
        assert!(
            peak <= 2,
            "expected max concurrency <= 2, observed peak {peak} ({observed:?})"
        );
        assert_eq!(
            peak, 2,
            "expected concurrency cap of 2 to actually run 2 jobs in parallel ({observed:?})"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn kills_entire_process_group_on_timeout_leaving_no_lingering_grandchildren() {
        let tmp = tempfile::tempdir().unwrap();
        let pid_file = tmp.path().join("grandchild.pid");
        let pid_file_str = pid_file.to_string_lossy();

        let unix_body = format!(
            r#"cat >/dev/null
sleep 60 &
gpid=$!
echo "$gpid" > "{pid_file_str}"
sleep 60"#
        );
        let hung_claude = write_mock_script(tmp.path(), "claude_hung", &unix_body, "");

        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, hung_claude);
        overrides.insert(CliKind::Codex, tmp.path().join("missing-codex"));
        overrides.insert(CliKind::Gemini, tmp.path().join("missing-gemini"));

        let runner = LocalSubprocessRunner::new(2, overrides)
            .with_sandbox_dir(tmp.path().join("outwriter-sandbox"));

        let started = Instant::now();
        let err = runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: "trigger timeout".to_string(),
                allow_web_search: false,
                timeout: Duration::from_millis(300),
            })
            .await
            .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "timeout took too long: {:?}",
            started.elapsed()
        );
        assert!(
            err.to_string().to_lowercase().contains("timed out")
                || err.to_string().to_lowercase().contains("timeout"),
            "unexpected timeout error: {err}"
        );

        let raw_pid = std::fs::read_to_string(&pid_file)
            .expect("grandchild pid file should have been written before timeout");
        let grandchild_pid: i32 = raw_pid.trim().parse().unwrap();

        tokio::time::sleep(Duration::from_millis(100)).await;

        let alive = unsafe { libc::kill(grandchild_pid, 0) == 0 };
        if alive {
            unsafe {
                libc::kill(grandchild_pid, libc::SIGKILL);
            }
        }
        assert!(
            !alive,
            "grandchild process {grandchild_pid} lingered after timeout process-group kill"
        );
    }

    #[tokio::test]
    async fn streams_tokens_raw_lines_and_done_via_arc_dyn_cli_runner() {
        let tmp = tempfile::tempdir().unwrap();
        let stream_claude = write_mock_script(
            tmp.path(),
            "claude_stream",
            r#"cat >/dev/null
printf '%s\n' '{"type":"system","subtype":"init"}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello "}}}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"OutWriter"}}}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"Hello OutWriter"}'"#,
            r#"more >nul
echo {"type":"system","subtype":"init"}
echo {"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"Hello "}}}
echo {"type":"stream_event","event":{"type":"content_block_delta","delta":{"type":"text_delta","text":"OutWriter"}}}
echo {"type":"result","subtype":"success","is_error":false,"result":"Hello OutWriter"}"#,
        );

        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, stream_claude);

        let runner: Arc<dyn CliRunner> = Arc::new(
            LocalSubprocessRunner::new(2, overrides)
                .with_sandbox_dir(tmp.path().join("outwriter-sandbox")),
        );

        let (tx, mut rx) = mpsc::channel(32);
        let runner_in_task = runner.clone();
        let handle = tokio::spawn(async move {
            runner_in_task
                .stream(
                    CliRequest {
                        role: StageRole::KeywordChat,
                        prompt: "plan keywords".to_string(),
                        allow_web_search: true,
                        timeout: Duration::from_secs(10),
                    },
                    tx,
                )
                .await
                .unwrap()
        });

        let mut tokens = Vec::new();
        let mut raw_lines = Vec::new();
        let mut done_resp = None;
        while let Some(ev) = rx.recv().await {
            match ev {
                CliStreamEvent::Token(t) => tokens.push(t),
                CliStreamEvent::RawLine(line) => raw_lines.push(line),
                CliStreamEvent::Done(resp) => done_resp = Some(resp),
            }
        }

        let final_resp = handle.await.unwrap();
        assert_eq!(final_resp.provider, CliKind::Claude);
        assert_eq!(final_resp.text, "Hello OutWriter");
        assert_eq!(tokens, vec!["Hello ".to_string(), "OutWriter".to_string()]);
        assert_eq!(raw_lines.len(), 4);
        assert_eq!(done_resp, Some(final_resp));
    }

    #[test]
    fn parses_json_envelopes_windows_cmd_wrappers_and_which_discovery() {
        assert_eq!(
            parse_cli_json_output(
                CliKind::Claude,
                r#"{"type":"result","subtype":"success","is_error":false,"result":"Claude reply"}"#
            )
            .unwrap(),
            "Claude reply"
        );
        assert!(
            parse_cli_json_output(
                CliKind::Claude,
                r#"{"type":"result","is_error":true,"result":"Authentication required"}"#
            )
            .is_err()
        );

        let codex_jsonl = concat!(
            r#"{"type":"thread.started","thread_id":"0194"}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"r1","type":"reasoning","text":"thinking"}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"Codex audit pass"}}"#,
            "\n",
            r#"{"type":"turn.completed"}"#
        );
        assert_eq!(
            parse_cli_json_output(CliKind::Codex, codex_jsonl).unwrap(),
            "Codex audit pass"
        );

        let gemini_out =
            "Loaded cached credentials.\n{\n  \"response\": \"Gemini SERP brief\",\n  \"stats\": {}\n}\n";
        assert_eq!(
            parse_cli_json_output(CliKind::Gemini, gemini_out).unwrap(),
            "Gemini SERP brief"
        );

        let args = cli_invocation_args(CliKind::Claude, false, false);
        let cmd_spec = build_command_launch_spec(
            Path::new(r"C:\Users\Dev User\AppData\Roaming\npm\claude.cmd"),
            &args,
            true,
        )
        .unwrap();
        match cmd_spec {
            CommandLaunchSpec::WindowsCmdWrapper {
                cmd_exe,
                prefix_args,
                raw_command,
            } => {
                assert_eq!(cmd_exe, PathBuf::from("cmd.exe"));
                assert_eq!(prefix_args, vec!["/d", "/s", "/c"]);
                assert!(
                    raw_command.starts_with("\"\""),
                    "outer quotes required for cmd /s /c: {raw_command}"
                );
                assert!(raw_command.ends_with('"'));
                assert!(
                    raw_command.contains(r"C:\Users\Dev User\AppData\Roaming\npm\claude.cmd")
                );
            }
            other => panic!("expected WindowsCmdWrapper, got {other:?}"),
        }

        assert!(
            build_command_launch_spec(
                Path::new(r"C:\Users\evil&whoami\claude.cmd"),
                &args,
                true,
            )
            .is_err()
        );

        let exe_spec = build_command_launch_spec(
            Path::new(r"C:\Program Files\Claude\claude.exe"),
            &args,
            true,
        )
        .unwrap();
        assert!(matches!(exe_spec, CommandLaunchSpec::Direct { .. }));

        // Cross-OS augmented PATH directory list checks (macOS + Windows)
        let mac_dirs = build_augmented_path_dirs(
            Some(OsStr::new("/usr/bin:/bin")),
            false,
            Some(Path::new("/Users/tester")),
            None,
            None,
        );
        assert!(mac_dirs.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert!(mac_dirs.contains(&PathBuf::from("/usr/local/bin")));
        assert!(mac_dirs.contains(&PathBuf::from("/Users/tester/.local/bin")));
        assert!(mac_dirs.contains(&PathBuf::from("/Users/tester/.npm-global/bin")));

        let win_dirs = build_augmented_path_dirs(
            None,
            true,
            Some(Path::new(r"C:\Users\tester")),
            Some(Path::new(r"C:\Users\tester\AppData\Roaming")),
            Some(Path::new(r"C:\Users\tester\AppData\Local")),
        );
        assert!(win_dirs.contains(&PathBuf::from(r"C:\Users\tester\AppData\Roaming").join("npm")));
        assert!(
            win_dirs.contains(&PathBuf::from(r"C:\Users\tester\AppData\Local").join("Programs"))
        );
        assert!(
            win_dirs.contains(
                &PathBuf::from(r"C:\Users\tester")
                    .join(".local")
                    .join("bin")
            )
        );

        let tmp = tempfile::tempdir().unwrap();
        let bin_dir = tmp.path().join("custom-bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let discovered_codex = write_named_binary_script(&bin_dir, "codex", "exit 0", "exit /b 0");

        let runner = LocalSubprocessRunner::new(2, HashMap::new())
            .with_search_path(bin_dir.as_os_str().to_os_string());
        assert_eq!(
            runner.resolve_binary(CliKind::Codex).unwrap(),
            discovered_codex
        );
        assert!(runner.resolve_binary(CliKind::Gemini).is_err());

        let settings = MachineSettings {
            singleton_id: 1,
            scheduler_enabled: false,
            max_concurrent_clis: 3,
            cli_paths_json: serde_json::json!({
                "codex": discovered_codex.to_string_lossy()
            })
            .to_string(),
            model_config_json: "{}".to_string(),
            vault_mode: crate::models::VaultMode::EncryptedFile,
        };
        let from_settings = LocalSubprocessRunner::from_machine_settings(&settings).unwrap();
        assert_eq!(from_settings.max_concurrency(), 3);
        assert_eq!(
            from_settings.resolve_binary(CliKind::Codex).unwrap(),
            discovered_codex
        );
    }

    #[tokio::test]
    async fn provider_doctor_reports_healthy_hung_and_missing_providers_without_hanging() {
        let tmp = tempfile::tempdir().unwrap();
        let healthy_claude = write_echo_mock_for_provider(tmp.path(), CliKind::Claude);
        let hung_codex = write_mock_script(
            tmp.path(),
            "codex_hang_ver",
            "sleep 30",
            "powershell.exe -NoProfile -NonInteractive -Command \"Start-Sleep -Seconds 30\"",
        );

        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Claude, healthy_claude.clone());
        overrides.insert(CliKind::Codex, hung_codex);
        overrides.insert(CliKind::Gemini, tmp.path().join("missing-gemini"));

        let runner = LocalSubprocessRunner::new(2, overrides)
            .with_sandbox_dir(tmp.path().join("outwriter-sandbox"));
        let doctor = ProviderDoctor::new(runner).with_probe_timeout(Duration::from_millis(250));

        let started = Instant::now();
        let report = doctor.diagnose().await;
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "doctor hung: {:?}",
            started.elapsed()
        );
        assert_eq!(report.len(), 3);

        let claude_health = report
            .iter()
            .find(|h| h.provider == CliKind::Claude)
            .unwrap();
        assert!(claude_health.available);
        assert!(claude_health.ready);
        assert_eq!(claude_health.binary_path.as_ref(), Some(&healthy_claude));
        assert_eq!(
            claude_health.version.as_deref(),
            Some("claude 1.0.24 (Claude Code)")
        );
        assert!(claude_health.error.is_none());

        let codex_health = report
            .iter()
            .find(|h| h.provider == CliKind::Codex)
            .unwrap();
        assert!(codex_health.available);
        assert!(!codex_health.ready);
        assert!(codex_health.version.is_none());
        assert!(codex_health.error.is_some());

        let gemini_health = report
            .iter()
            .find(|h| h.provider == CliKind::Gemini)
            .unwrap();
        assert!(!gemini_health.available);
        assert!(!gemini_health.ready);
        assert!(gemini_health.binary_path.is_none());
        assert!(gemini_health.error.is_some());
    }

    #[tokio::test]
    async fn gemini_legacy_0_1_fallback_retries_without_output_format_and_parses_plain_stdout() {
        let tmp = tempfile::tempdir().unwrap();
        let legacy_gemini = write_mock_script(
            tmp.path(),
            "gemini_0_1_18",
            r#"for arg in "$@"; do
  if [ "$arg" = "--output-format" ]; then
    echo "Unknown arguments: output-format, outputFormat" >&2
    exit 1
  fi
done
data=$(cat)
printf "Legacy Gemini Response: %s\n" "$data""#,
            r#"echo %* | findstr /C:"--output-format" >nul
if %errorlevel%==0 (
  echo Unknown arguments: output-format, outputFormat 1>&2
  exit /b 1
)
powershell.exe -NoProfile -NonInteractive -Command "$s = [Console]::In.ReadToEnd(); Write-Output ('Legacy Gemini Response: ' + $s)""#,
        );

        let mut overrides = HashMap::new();
        overrides.insert(CliKind::Gemini, legacy_gemini);
        let runner = LocalSubprocessRunner::new(2, overrides)
            .with_sandbox_dir(tmp.path().join("outwriter-sandbox"));

        let res = runner
            .run_for_provider(
                CliKind::Gemini,
                CliRequest {
                    role: StageRole::FactExtraction,
                    prompt: "hello-legacy".to_string(),
                    allow_web_search: false,
                    timeout: Duration::from_secs(5),
                },
            )
            .await
            .unwrap();
        assert_eq!(res.provider, CliKind::Gemini);
        assert_eq!(res.text, "Legacy Gemini Response: hello-legacy");
    }

    #[test]
    fn cli_invocation_args_with_model_appends_model_flag_for_all_clis() {
        let claude_args =
            cli_invocation_args_with_model(CliKind::Claude, false, false, Some("claude-sonnet-4-5"));
        assert!(claude_args.windows(2).any(|w| w == ["--model", "claude-sonnet-4-5"]));

        let codex_args =
            cli_invocation_args_with_model(CliKind::Codex, true, false, Some("gpt-5"));
        assert!(codex_args.windows(2).any(|w| w == ["--model", "gpt-5"]));

        let gemini_args =
            cli_invocation_args_with_model(CliKind::Gemini, false, false, Some("gemini-2.5-pro"));
        assert!(gemini_args.windows(2).any(|w| w == ["--model", "gemini-2.5-pro"]));

        assert!(validate_local_model_base_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(validate_local_model_base_url("https://models.internal.example/v1").is_ok());
        assert!(validate_local_model_base_url("http://example.com/v1").is_err());
    }

    #[tokio::test]
    async fn local_model_runner_discovers_and_executes_openai_compatible_chat_completions() {
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/models"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "data": [
                    { "id": "qwen2.5:32b" },
                    { "id": "llama3.3:70b" }
                ]
            })))
            .mount(&server)
            .await;

        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "choices": [
                    {
                        "message": {
                            "role": "assistant",
                            "content": "Local Qwen response"
                        }
                    }
                ]
            })))
            .mount(&server)
            .await;

        let base_url = format!("{}/v1", server.uri());
        let discovered = discover_local_models(&base_url).await.unwrap();
        assert_eq!(discovered, vec!["llama3.3:70b", "qwen2.5:32b"]);

        let settings = MachineSettings {
            model_config_json: serde_json::json!({
                "preferred_provider": "local_model",
                "cli_models": { "claude": "claude-sonnet-4-5" },
                "local_model": {
                    "enabled": true,
                    "base_url": base_url,
                    "model": "qwen2.5:32b"
                }
            })
            .to_string(),
            ..MachineSettings::default()
        };
        let runner = LocalSubprocessRunner::from_machine_settings(&settings).unwrap();
        assert_eq!(
            runner.provider_chain_for_role(StageRole::ArticleDraft)[0],
            CliKind::LocalModel
        );

        let resp = runner
            .run(CliRequest {
                role: StageRole::ArticleDraft,
                prompt: "Write an outline".to_string(),
                allow_web_search: false,
                timeout: Duration::from_secs(5),
            })
            .await
            .unwrap();
        assert_eq!(resp.provider, CliKind::LocalModel);
        assert_eq!(resp.text, "Local Qwen response");
    }
}
