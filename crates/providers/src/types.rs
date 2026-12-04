use std::path::PathBuf;
use std::time::Duration;

use agent_runner_core::Usage;
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Capabilities {
    pub headless: bool,
    pub streaming_events: bool,
    pub session_resume: bool,
    pub structured_final_output: bool,
    pub usage_reporting: bool,
    pub rate_limit_events: bool,
    pub cost_reporting: bool,
    pub sandboxing: bool,
    pub permission_modes: bool,
    pub cancellation: bool,
    pub mcp: bool,
    pub hooks: bool,
    pub auth_status: bool,
}

impl Capabilities {
    pub fn entries(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("headless execution", self.headless),
            ("streaming events", self.streaming_events),
            ("session resume", self.session_resume),
            ("structured final output", self.structured_final_output),
            ("token usage", self.usage_reporting),
            ("rate limit events", self.rate_limit_events),
            ("cost reporting", self.cost_reporting),
            ("sandboxing", self.sandboxing),
            ("permission modes", self.permission_modes),
            ("cancellation", self.cancellation),
            ("mcp", self.mcp),
            ("hooks", self.hooks),
            ("auth status", self.auth_status),
        ]
    }
}

#[derive(Debug, Clone)]
pub struct ExecutionRequest {
    pub cwd: PathBuf,
    pub prompt: String,
    pub model: Option<String>,
    pub resume_session: Option<String>,
    pub timeout: Duration,
    pub prompt_file: Option<PathBuf>,
    pub allowed_commands: Vec<String>,
    pub read_only: bool,
}

#[derive(Debug, Clone)]
pub struct Invocation {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub env: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderEvent {
    SessionStarted {
        native_session_id: String,
        model: Option<String>,
    },
    Message {
        text: String,
    },
    ToolUse {
        tool: String,
        detail: String,
    },
    CommandExecuted {
        command: String,
        exit_code: Option<i32>,
        /// Present when the provider reports output together with the command (Codex).
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<String>,
    },
    /// Output that arrives after the command was reported (Claude Code's tool results).
    CommandOutput {
        command: String,
        output: String,
        failed: bool,
    },
    FileChanged {
        path: String,
    },
    RateLimit {
        status: String,
        limit_type: Option<String>,
        resets_at: Option<DateTime<Utc>>,
        utilization: Option<f64>,
    },
    Usage {
        usage: Usage,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    UsageLimit,
    RateLimit,
    Authentication,
    Network,
    ProviderOutage,
    Unsupported,
    Permission,
    InvalidOutput,
    Crash,
    Timeout,
    ContextExhausted,
    Cancelled,
    NotInstalled,
    Execution,
}

impl FailureKind {
    pub fn is_transient(self) -> bool {
        matches!(
            self,
            FailureKind::UsageLimit
                | FailureKind::RateLimit
                | FailureKind::Network
                | FailureKind::ProviderOutage
        )
    }

    pub fn ends_session_early(self) -> bool {
        matches!(self, FailureKind::Timeout | FailureKind::ContextExhausted)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FailureKind::UsageLimit => "usage_limit",
            FailureKind::RateLimit => "rate_limit",
            FailureKind::Authentication => "authentication",
            FailureKind::Network => "network",
            FailureKind::ProviderOutage => "provider_outage",
            FailureKind::Unsupported => "unsupported",
            FailureKind::Permission => "permission",
            FailureKind::InvalidOutput => "invalid_output",
            FailureKind::Crash => "crash",
            FailureKind::Timeout => "timeout",
            FailureKind::ContextExhausted => "context_exhausted",
            FailureKind::Cancelled => "cancelled",
            FailureKind::NotInstalled => "not_installed",
            FailureKind::Execution => "execution",
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Failure {
    pub kind: FailureKind,
    pub message: String,
    pub retry_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct ExecutionOutcome {
    pub succeeded: bool,
    pub final_message: Option<String>,
    pub native_session_id: Option<String>,
    pub model: Option<String>,
    pub usage: Usage,
    pub failure: Option<Failure>,
    pub commands: Vec<String>,
    pub files_touched: Vec<String>,
    pub duration_ms: u64,
    pub exit_code: Option<i32>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProbeReport {
    pub id: String,
    pub display_name: String,
    pub installed: bool,
    pub program: Option<String>,
    pub version: Option<String>,
    pub authenticated: Option<bool>,
    pub auth_detail: Option<String>,
    pub capabilities: Capabilities,
    pub support: SupportLevel,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SupportLevel {
    Supported,
    Custom,
}
