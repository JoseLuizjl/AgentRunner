mod app;
mod paths;
mod project;

pub use app::{
    AppConfig, ContextLevel, DashboardConfig, MemoryConfig, ProviderConfig, RunDefaults,
};
pub use paths::{AppPaths, HOME_ENV, normalize_path, path_key, strip_verbatim_prefix};
pub use project::{
    ConfigSource, CustomWorkflow, ExecutionConfig, LoadedProjectConfig, PROJECT_CONFIG_DIR,
    PROJECT_CONFIG_FILE, ProjectConfig, ProjectSection, ReviewConfig, VerificationCommand,
};

use std::path::PathBuf;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("could not determine a home directory; set AGENT_RUNNER_HOME")]
    NoHome,
    #[error("could not read {path}: {source}")]
    Read {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("could not write {path}: {source}")]
    Write {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("invalid configuration in {path}: {message}")]
    Parse { path: PathBuf, message: String },
}

pub type ConfigResult<T> = Result<T, ConfigError>;

pub(crate) fn read_toml<T: serde::de::DeserializeOwned + Default>(
    path: &std::path::Path,
) -> ConfigResult<(T, Option<String>)> {
    match std::fs::read_to_string(path) {
        Ok(text) => toml::from_str(&text)
            .map(|value| (value, Some(text)))
            .map_err(|error| ConfigError::Parse {
                path: path.to_path_buf(),
                message: error.to_string(),
            }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok((T::default(), None)),
        Err(source) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

pub(crate) fn write_atomic(path: &std::path::Path, contents: &str) -> ConfigResult<()> {
    let error = |source| ConfigError::Write {
        path: path.to_path_buf(),
        source,
    };
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(error)?;
    }
    let temporary = path.with_extension("tmp");
    std::fs::write(&temporary, contents).map_err(error)?;
    std::fs::rename(&temporary, path).map_err(error)
}
