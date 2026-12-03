use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::error::DomainError;
use crate::string_enum;

string_enum! {
    pub enum TaskStatus {
        Pending => "pending",
        Running => "running",
        Verifying => "verifying",
        Retrying => "retrying",
        Waiting => "waiting",
        Blocked => "blocked",
        Completed => "completed",
        Failed => "failed",
        Cancelled => "cancelled",
    }
}

string_enum! {
    pub enum Priority {
        Critical => "critical",
        High => "high",
        Medium => "medium",
        Low => "low",
    }
}

string_enum! {
    pub enum TaskKind {
        Task => "task",
        Bug => "bug",
        Feature => "feature",
        Improvement => "improvement",
        Polish => "polish",
        Refactor => "refactor",
        Debt => "debt",
        Research => "research",
        Design => "design",
        Test => "test",
        Docs => "docs",
        Chore => "chore",
    }
}

string_enum! {
    pub enum CompletionSource {
        Verified => "verified",
        AgentReported => "agent_reported",
        Manual => "manual",
        Imported => "imported",
    }
}

impl Priority {
    pub fn rank(self) -> u8 {
        match self {
            Priority::Critical => 0,
            Priority::High => 1,
            Priority::Medium => 2,
            Priority::Low => 3,
        }
    }
}

impl TaskStatus {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
        )
    }

    pub fn is_active(self) -> bool {
        matches!(self, TaskStatus::Running | TaskStatus::Verifying)
    }

    pub fn is_schedulable(self) -> bool {
        matches!(self, TaskStatus::Pending | TaskStatus::Retrying)
    }

    pub fn can_transition_to(self, next: TaskStatus) -> bool {
        use TaskStatus::*;
        if self == next {
            return false;
        }
        match self {
            Pending => matches!(next, Running | Blocked | Cancelled | Completed | Waiting),
            Running => matches!(
                next,
                Verifying | Retrying | Failed | Blocked | Waiting | Pending | Cancelled | Completed
            ),
            Verifying => matches!(
                next,
                Completed | Retrying | Failed | Pending | Cancelled | Blocked
            ),
            Retrying => matches!(next, Running | Blocked | Cancelled | Pending | Completed),
            Waiting => matches!(next, Running | Pending | Retrying | Blocked | Cancelled),
            Blocked => matches!(next, Pending | Cancelled | Completed),
            Completed | Failed | Cancelled => matches!(next, Pending),
        }
    }

    pub fn transition(self, next: TaskStatus) -> Result<TaskStatus, DomainError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(DomainError::InvalidTransition {
                from: self.to_string(),
                to: next.to_string(),
            })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Task {
    pub id: i64,
    pub project_id: i64,
    pub key: String,
    pub title: String,
    pub description: Option<String>,
    pub kind: TaskKind,
    pub priority: Priority,
    pub status: TaskStatus,
    pub feature_id: Option<i64>,
    pub milestone_id: Option<i64>,
    pub parent_id: Option<i64>,
    pub labels: Vec<String>,
    pub acceptance_criteria: Vec<String>,
    pub source_refs: Vec<String>,
    pub attempts: u32,
    pub max_attempts: u32,
    #[serde(default)]
    pub continuations: u32,
    pub not_before: Option<DateTime<Utc>>,
    pub blocked_reason: Option<String>,
    pub lease_owner: Option<String>,
    pub lease_expires_at: Option<DateTime<Utc>>,
    pub completion_source: Option<CompletionSource>,
    pub position: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
}

impl Task {
    pub fn attempts_exhausted(&self) -> bool {
        self.attempts >= self.max_attempts
    }

    pub fn lease_is_live(&self, now: DateTime<Utc>) -> bool {
        self.lease_owner.is_some() && self.lease_expires_at.is_some_and(|expiry| expiry > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_states_only_reopen() {
        for status in [
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ] {
            assert!(status.can_transition_to(TaskStatus::Pending));
            assert!(!status.can_transition_to(TaskStatus::Running));
        }
    }

    #[test]
    fn verification_gates_completion_path() {
        assert!(TaskStatus::Running.can_transition_to(TaskStatus::Verifying));
        assert!(TaskStatus::Verifying.can_transition_to(TaskStatus::Completed));
        assert!(TaskStatus::Verifying.can_transition_to(TaskStatus::Retrying));
        assert!(TaskStatus::Retrying.can_transition_to(TaskStatus::Running));
    }

    #[test]
    fn self_transition_is_rejected() {
        let error = TaskStatus::Pending.transition(TaskStatus::Pending);
        assert!(error.is_err());
    }

    #[test]
    fn parses_flexible_spellings() {
        assert_eq!(
            "In-Progress".parse::<crate::feature::FeatureMaturity>(),
            Ok(crate::feature::FeatureMaturity::InProgress)
        );
        assert_eq!(" HIGH ".parse::<Priority>(), Ok(Priority::High));
        assert!("urgent".parse::<Priority>().is_err());
    }
}
