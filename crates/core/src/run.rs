use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::string_enum;

string_enum! {
    pub enum RunStatus {
        Queued => "queued",
        Running => "running",
        Waiting => "waiting",
        Paused => "paused",
        Interrupted => "interrupted",
        Completed => "completed",
        Stopped => "stopped",
        Failed => "failed",
    }
}

string_enum! {
    /// How much a run adds to what the agent is asked to do. `Native` sends the objective,
    /// continuation state and the result block. `Task` adds the checks, rules and configured
    /// context. `Managed` is `Task` plus required approved verification commands, an explicit
    /// completion report and a review session for every change.
    #[derive(Default)]
    pub enum ExecutionMode {
        Native => "native",
        #[default]
        Task => "task",
        Managed => "managed",
    }
}

string_enum! {
    pub enum ExitReason {
        ScopeComplete => "scope_complete",
        NoActionableTasks => "no_actionable_tasks",
        BudgetExhausted => "budget_exhausted",
        NoProgress => "no_progress",
        StopRequested => "stop_requested",
        PauseRequested => "pause_requested",
        ProviderUnavailable => "provider_unavailable",
        UsageLimit => "usage_limit",
        AuthenticationRequired => "authentication_required",
        EnvironmentBlocked => "environment_blocked",
        PermissionRequired => "permission_required",
        Crashed => "crashed",
        Error => "error",
    }
}

string_enum! {
    pub enum SessionStatus {
        Running => "running",
        Succeeded => "succeeded",
        Failed => "failed",
        Cancelled => "cancelled",
        TimedOut => "timed_out",
        Interrupted => "interrupted",
    }
}

string_enum! {
    pub enum SessionOrigin {
        AgentRunner => "agent_runner",
        Hook => "hook",
        Manual => "manual",
    }
}

impl RunStatus {
    pub fn is_finished(self) -> bool {
        matches!(
            self,
            RunStatus::Completed | RunStatus::Stopped | RunStatus::Failed
        )
    }

    pub fn is_resumable(self) -> bool {
        matches!(
            self,
            RunStatus::Waiting | RunStatus::Paused | RunStatus::Interrupted | RunStatus::Queued
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunBudget {
    pub max_iterations: Option<u32>,
    pub max_tasks: Option<u32>,
    pub max_minutes: Option<u32>,
    pub max_consecutive_no_progress: u32,
    pub session_timeout_minutes: u32,
}

impl Default for RunBudget {
    fn default() -> Self {
        RunBudget {
            max_iterations: Some(50),
            max_tasks: None,
            max_minutes: None,
            max_consecutive_no_progress: 3,
            session_timeout_minutes: 60,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct RunScope {
    pub task_keys: Vec<String>,
    pub milestone_key: Option<String>,
    pub labels: Vec<String>,
    #[serde(default)]
    pub worktree_slot: Option<u32>,
    /// Branch that receives verified work from isolated runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_branch: Option<String>,
}

impl RunScope {
    pub fn is_unrestricted(&self) -> bool {
        self.task_keys.is_empty() && self.milestone_key.is_none() && self.labels.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub project_id: i64,
    pub provider: String,
    pub status: RunStatus,
    pub workflow: String,
    #[serde(default)]
    pub mode: ExecutionMode,
    pub scope: RunScope,
    pub budget: RunBudget,
    pub allow_provider_fallback: bool,
    pub iterations: u32,
    pub tasks_completed: u32,
    pub consecutive_no_progress: u32,
    #[serde(default)]
    pub auto_resumes: u32,
    pub owner_pid: Option<u32>,
    pub heartbeat_at: Option<DateTime<Utc>>,
    pub resume_at: Option<DateTime<Utc>>,
    pub wait_reason: Option<String>,
    pub stop_requested: bool,
    pub pause_requested: bool,
    pub exit_reason: Option<ExitReason>,
    pub created_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Session {
    pub id: String,
    pub project_id: i64,
    pub run_id: Option<String>,
    pub task_id: Option<i64>,
    pub provider: String,
    pub model: Option<String>,
    pub native_session_id: Option<String>,
    pub origin: SessionOrigin,
    pub objective: Option<String>,
    pub status: SessionStatus,
    pub exit_reason: Option<String>,
    pub attempt: u32,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub usage: Usage,
    pub log_path: Option<String>,
    pub files_changed: Vec<String>,
    pub summary: Option<String>,
    /// Git tree ids of the working directory when the session started and ended, written to the
    /// repository's object store without a ref.
    pub start_tree: Option<String>,
    pub end_tree: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Usage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub cache_write_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub source: UsageSource,
}

/// Usage summed over sessions. Cached input is kept apart because providers bill and count it
/// against limits very differently from new input, and it usually dominates long sessions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct UsageTotals {
    pub sessions_reported: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_tokens: u64,
}

impl UsageTotals {
    pub fn add(&mut self, usage: &Usage) {
        if usage.source == UsageSource::Unavailable {
            return;
        }
        self.sessions_reported += 1;
        self.input_tokens += usage.input_tokens.unwrap_or(0);
        self.output_tokens += usage.output_tokens.unwrap_or(0);
        self.cache_read_tokens += usage.cache_read_tokens.unwrap_or(0);
        self.cache_write_tokens += usage.cache_write_tokens.unwrap_or(0);
    }

    pub fn of<'a>(usages: impl IntoIterator<Item = &'a Usage>) -> UsageTotals {
        let mut totals = UsageTotals::default();
        for usage in usages {
            totals.add(usage);
        }
        totals
    }

    /// New input plus cache writes plus output: the part that isn't a cheap cache read.
    pub fn uncached(&self) -> u64 {
        self.input_tokens + self.cache_write_tokens + self.output_tokens
    }
}

string_enum! {
    pub enum UsageSource {
        ProviderReported => "provider_reported",
        Estimated => "estimated",
        Unavailable => "unavailable",
    }
}

#[allow(clippy::derivable_impls)]
impl Default for UsageSource {
    fn default() -> Self {
        UsageSource::Unavailable
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verification {
    pub id: i64,
    pub project_id: i64,
    pub task_id: Option<i64>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub gate: String,
    pub command: String,
    pub exit_code: Option<i32>,
    pub passed: bool,
    pub output_excerpt: String,
    pub duration_ms: u64,
    pub revision: Option<String>,
    pub environment: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub id: i64,
    pub project_id: i64,
    pub run_id: Option<String>,
    pub task_id: Option<i64>,
    pub session_id: Option<String>,
    pub summary: String,
    pub git_head: Option<String>,
    pub git_dirty: bool,
    pub data: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub project_id: Option<i64>,
    pub run_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<i64>,
    pub kind: String,
    pub message: String,
    pub payload: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

#[cfg(test)]
mod usage_tests {
    use super::*;

    #[test]
    fn totals_keep_cached_input_apart_and_skip_unreported_sessions() {
        let codex = Usage {
            input_tokens: Some(156_215),
            output_tokens: Some(29_788),
            cache_read_tokens: Some(16_693_760),
            cache_write_tokens: Some(0),
            cost_usd: None,
            source: UsageSource::ProviderReported,
        };
        let unknown = Usage {
            input_tokens: None,
            output_tokens: None,
            cache_read_tokens: None,
            cache_write_tokens: None,
            cost_usd: None,
            source: UsageSource::Unavailable,
        };
        let totals = UsageTotals::of([&codex, &unknown]);
        assert_eq!(totals.sessions_reported, 1);
        assert_eq!(totals.uncached(), 186_003);
        assert_eq!(totals.cache_read_tokens, 16_693_760);
    }
}
