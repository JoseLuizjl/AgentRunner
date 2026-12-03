use std::path::{Path, PathBuf};

use agent_runner_core::text::content_hash;
use serde::{Deserialize, Serialize};

use crate::{ConfigResult, read_toml, write_atomic};

pub const PROJECT_CONFIG_DIR: &str = ".agent-runner";
pub const PROJECT_CONFIG_FILE: &str = "project.toml";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectConfig {
    pub project: ProjectSection,
    pub execution: ExecutionConfig,
    pub verify: Vec<VerificationCommand>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review: Option<ReviewConfig>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub workflow: Vec<CustomWorkflow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewConfig {
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomWorkflow {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    pub instructions: String,
    #[serde(default = "default_true")]
    pub changes_code: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectSection {
    pub name: Option<String>,
    pub description: Option<String>,
    pub profiles: Vec<String>,
    pub instructions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ExecutionConfig {
    pub provider: Option<String>,
    pub max_attempts: u32,
    pub max_continuations: u32,
    pub commit_after_task: bool,
    pub require_changes: bool,
    pub allow_dirty_start: bool,
}

impl Default for ExecutionConfig {
    fn default() -> Self {
        ExecutionConfig {
            provider: None,
            max_attempts: 3,
            max_continuations: 8,
            commit_after_task: false,
            require_changes: false,
            allow_dirty_start: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerificationCommand {
    pub name: String,
    pub run: String,
    #[serde(default = "default_timeout")]
    pub timeout_minutes: u32,
    #[serde(default = "default_true")]
    pub required: bool,
}

fn default_timeout() -> u32 {
    20
}

fn default_true() -> bool {
    true
}

impl ProjectConfig {
    pub fn path_for(project_root: &Path) -> PathBuf {
        project_root
            .join(PROJECT_CONFIG_DIR)
            .join(PROJECT_CONFIG_FILE)
    }

    pub fn load(project_root: &Path) -> ConfigResult<(ProjectConfig, Option<String>)> {
        let (config, text) = read_toml::<ProjectConfig>(&ProjectConfig::path_for(project_root))?;
        Ok((config, text.map(|text| content_hash(&text))))
    }

    pub fn save(&self, project_root: &Path) -> ConfigResult<String> {
        let text = self.to_toml();
        write_atomic(&ProjectConfig::path_for(project_root), &text)?;
        Ok(content_hash(&text))
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }

    pub fn exists(project_root: &Path) -> bool {
        ProjectConfig::path_for(project_root).is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_hashes_configuration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = ProjectConfig {
            verify: vec![VerificationCommand {
                name: "test".into(),
                run: "cargo test".into(),
                timeout_minutes: 10,
                required: true,
            }],
            ..ProjectConfig::default()
        };
        let hash = config.save(dir.path()).expect("save");
        let (loaded, loaded_hash) = ProjectConfig::load(dir.path()).expect("load");
        assert_eq!(loaded, config);
        assert_eq!(loaded_hash.as_deref(), Some(hash.as_str()));
    }

    #[test]
    fn absent_configuration_has_no_hash() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (config, hash) = ProjectConfig::load(dir.path()).expect("load");
        assert!(config.verify.is_empty());
        assert!(hash.is_none());
    }
}
