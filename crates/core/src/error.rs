use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("invalid {kind} '{value}' (expected one of: {})", expected.join(", "))]
pub struct ParseEnumError {
    pub kind: &'static str,
    pub value: String,
    pub expected: Vec<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DomainError {
    #[error("task cannot move from '{from}' to '{to}'")]
    InvalidTransition { from: String, to: String },
    #[error("dependency cycle detected: {}", path.join(" -> "))]
    DependencyCycle { path: Vec<String> },
    #[error("a task cannot depend on itself ({0})")]
    SelfDependency(String),
    #[error("unknown task reference '{0}'")]
    UnknownTask(String),
    #[error("{0}")]
    Invalid(String),
}
