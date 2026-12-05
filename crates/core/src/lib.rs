pub mod enums;
pub mod error;
pub mod feature;
pub mod graph;
pub mod memory;
pub mod project;
pub mod run;
pub mod scheduler;
pub mod task;
pub mod text;

pub use error::{DomainError, ParseEnumError};
pub use feature::{EvidenceKind, Feature, FeatureEvidence, FeatureMaturity};
pub use graph::TaskGraph;
pub use memory::{Memory, MemoryKind, Provenance};
pub use project::{
    Component, ComponentKind, Document, DocumentKind, Milestone, OperatingMode, OrganizationLevel,
    Project, ProjectProfile, ProjectState, Trust, Workspace,
};
pub use run::{
    Checkpoint, Event, ExecutionMode, ExitReason, Run, RunBudget, RunScope, RunStatus, Session,
    SessionOrigin, SessionStatus, Usage, UsageSource, UsageTotals, Verification,
};
pub use scheduler::{Readiness, Scheduler};
pub use task::{BlockerKind, CompletionSource, Priority, Task, TaskKind, TaskStatus};

pub fn now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}
