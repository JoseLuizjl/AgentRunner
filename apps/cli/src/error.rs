use agent_runner_config::ConfigError;
use agent_runner_store::StoreError;
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    Failure,
    NotFound,
    Invalid,
    Conflict,
    Unavailable,
    PermissionRequired,
}

impl ErrorKind {
    pub fn exit_code(self) -> u8 {
        match self {
            ErrorKind::Failure => 1,
            ErrorKind::NotFound => 3,
            ErrorKind::Invalid | ErrorKind::Conflict => 4,
            ErrorKind::Unavailable => 5,
            ErrorKind::PermissionRequired => 6,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CliError {
    pub kind: ErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl CliError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        CliError {
            kind,
            message: message.into(),
            hint: None,
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        CliError::new(ErrorKind::Invalid, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        CliError::new(ErrorKind::NotFound, message)
    }

    pub fn unavailable(message: impl Into<String>) -> Self {
        CliError::new(ErrorKind::Unavailable, message)
    }

    pub fn failure(message: impl Into<String>) -> Self {
        CliError::new(ErrorKind::Failure, message)
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

impl std::fmt::Display for CliError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl From<StoreError> for CliError {
    fn from(error: StoreError) -> Self {
        let kind = match &error {
            StoreError::NotFound(_) => ErrorKind::NotFound,
            StoreError::Conflict(_) => ErrorKind::Conflict,
            StoreError::Domain(_) => ErrorKind::Invalid,
            _ => ErrorKind::Failure,
        };
        CliError::new(kind, error.to_string())
    }
}

impl From<ConfigError> for CliError {
    fn from(error: ConfigError) -> Self {
        let kind = match &error {
            ConfigError::Parse { .. } => ErrorKind::Invalid,
            _ => ErrorKind::Failure,
        };
        CliError::new(kind, error.to_string())
    }
}

impl From<agent_runner_core::DomainError> for CliError {
    fn from(error: agent_runner_core::DomainError) -> Self {
        CliError::invalid(error.to_string())
    }
}

impl From<agent_runner_core::ParseEnumError> for CliError {
    fn from(error: agent_runner_core::ParseEnumError) -> Self {
        CliError::invalid(error.to_string())
    }
}

impl From<std::io::Error> for CliError {
    fn from(error: std::io::Error) -> Self {
        CliError::failure(error.to_string())
    }
}

impl From<agent_runner_process::ProcessError> for CliError {
    fn from(error: agent_runner_process::ProcessError) -> Self {
        let kind = match error {
            agent_runner_process::ProcessError::NotFound(_) => ErrorKind::Unavailable,
            _ => ErrorKind::Failure,
        };
        CliError::new(kind, error.to_string())
    }
}

pub type CliResult<T = ()> = Result<T, CliError>;

impl From<agent_runner_engine::EngineError> for CliError {
    fn from(error: agent_runner_engine::EngineError) -> Self {
        use agent_runner_engine::EngineError;
        match error {
            EngineError::Store(error) => error.into(),
            EngineError::Config(error) => error.into(),
            EngineError::Domain(error) => error.into(),
            EngineError::Process(error) => error.into(),
            EngineError::Io(error) => error.into(),
            EngineError::NotFound(message) => CliError::not_found(message),
            EngineError::Invalid(message) => CliError::invalid(message),
            EngineError::PermissionRequired(message) => {
                CliError::new(ErrorKind::PermissionRequired, message)
            }
            EngineError::Unavailable(message) => CliError::unavailable(message),
        }
    }
}
