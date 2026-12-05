use std::collections::BTreeMap;
use std::path::Path;

use agent_runner_core::ExecutionMode;
use serde::{Deserialize, Serialize};

use crate::{ConfigResult, read_toml, write_atomic};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub default_provider: Option<String>,
    pub runs: RunDefaults,
    pub dashboard: DashboardConfig,
    pub memory: MemoryConfig,
    pub providers: BTreeMap<String, ProviderConfig>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct MemoryConfig {
    pub embeddings: Option<String>,
    pub model: String,
    pub url: String,
}

impl Default for MemoryConfig {
    fn default() -> Self {
        MemoryConfig {
            embeddings: None,
            model: "all-minilm".to_string(),
            url: "http://127.0.0.1:11434".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RunDefaults {
    /// Unset means `native` for single requests and `task` for backlog runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<ExecutionMode>,
    pub context: ContextLevel,
    pub max_iterations: u32,
    pub max_consecutive_no_progress: u32,
    pub session_timeout_minutes: u32,
    pub allow_provider_fallback: bool,
    pub fallback_providers: Vec<String>,
    pub max_usage_limit_waits: u32,
    pub auto_resume_after_restart: bool,
    pub max_auto_resumes: u32,
}

/// How much Agent Runner adds to a task prompt beyond the task itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextLevel {
    /// The task, earlier attempts at it and the reporting protocol; nothing about the rest of the project.
    Minimal,
    /// Also prerequisites, related project memory and where the agent instructions are.
    #[default]
    Standard,
}

impl Default for RunDefaults {
    fn default() -> Self {
        RunDefaults {
            mode: None,
            context: ContextLevel::Standard,
            max_iterations: 0,
            max_consecutive_no_progress: 3,
            session_timeout_minutes: 90,
            allow_provider_fallback: false,
            fallback_providers: Vec::new(),
            max_usage_limit_waits: 12,
            auto_resume_after_restart: true,
            max_auto_resumes: 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct DashboardConfig {
    pub host: String,
    pub port: u16,
}

impl Default for DashboardConfig {
    fn default() -> Self {
        DashboardConfig {
            host: "127.0.0.1".to_string(),
            port: 43871,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderConfig {
    pub kind: Option<String>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub model: Option<String>,
    pub permission_mode: Option<String>,
    pub sandbox: Option<String>,
    pub extra_args: Vec<String>,
    pub enabled: Option<bool>,
}

impl AppConfig {
    pub fn load(path: &Path) -> ConfigResult<AppConfig> {
        read_toml::<AppConfig>(path).map(|(config, _)| config)
    }

    pub fn save(&self, path: &Path) -> ConfigResult<()> {
        let text = toml::to_string_pretty(self).unwrap_or_default();
        write_atomic(path, &text)
    }

    pub fn provider(&self, name: &str) -> ProviderConfig {
        self.providers.get(name).cloned().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_yields_defaults_and_roundtrips() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let mut config = AppConfig::load(&path).expect("defaults");
        assert_eq!(config.dashboard.port, 43871);
        config.default_provider = Some("codex".into());
        config.providers.insert(
            "local".into(),
            ProviderConfig {
                kind: Some("command".into()),
                command: Some("my-agent".into()),
                args: vec!["--prompt-file".into(), "{prompt_file}".into()],
                ..ProviderConfig::default()
            },
        );
        config.save(&path).expect("save");
        assert_eq!(AppConfig::load(&path).expect("reload"), config);
    }

    #[test]
    fn rejects_unknown_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "unknown_key = 1\n").expect("write");
        assert!(AppConfig::load(&path).is_err());
    }
}
