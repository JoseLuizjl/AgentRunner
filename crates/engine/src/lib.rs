pub mod bootstrap;
pub mod context;
pub mod diff;
pub mod export;
pub mod github;
pub mod instructions;
pub mod isolation;
pub mod knowledge;
pub mod organizer;
pub mod registry;
pub mod report;
pub mod review;
pub mod run;
pub mod semantic;
pub mod spec;
pub mod verification;
pub mod workflows;

use agent_runner_store::StoreError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum EngineError {
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Config(#[from] agent_runner_config::ConfigError),
    #[error(transparent)]
    Domain(#[from] agent_runner_core::DomainError),
    #[error(transparent)]
    Process(#[from] agent_runner_process::ProcessError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
    #[error("{0}")]
    PermissionRequired(String),
    #[error("{0}")]
    Unavailable(String),
}

pub type EngineResult<T> = Result<T, EngineError>;
