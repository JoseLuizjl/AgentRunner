use std::path::{Path, PathBuf};

use agent_runner_core::text::content_hash;
use serde::{Deserialize, Serialize};

use crate::{AppPaths, ConfigError, ConfigResult, read_toml, write_atomic};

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<agent_runner_core::ExecutionMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<crate::ContextLevel>,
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
            mode: None,
            context: None,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigSource {
    /// `.agent-runner/project.toml` inside the repository. Its commands come from repository
    /// content, so they run only after the user approves the exact file.
    Repository,
    /// Agent Runner's own config directory, written by the user or by Agent Runner.
    External,
    /// No file yet; defaults apply and saving creates the external file.
    Default,
}

#[derive(Debug, Clone)]
pub struct LoadedProjectConfig {
    pub config: ProjectConfig,
    pub hash: Option<String>,
    pub source: ConfigSource,
    pub path: PathBuf,
}

impl LoadedProjectConfig {
    /// Whether the verification commands may run. Only repository files need approval.
    pub fn trusted(&self, approved_hash: Option<&str>) -> bool {
        match self.source {
            ConfigSource::Repository => {
                self.hash.is_some() && self.hash.as_deref() == approved_hash
            }
            ConfigSource::External | ConfigSource::Default => true,
        }
    }
}

impl ProjectConfig {
    pub fn repository_path(project_root: &Path) -> PathBuf {
        project_root
            .join(PROJECT_CONFIG_DIR)
            .join(PROJECT_CONFIG_FILE)
    }

    pub fn external_path(paths: &AppPaths, project_slug: &str) -> PathBuf {
        paths
            .config_dir
            .join("projects")
            .join(format!("{project_slug}.toml"))
    }

    /// A repository file is used when one exists, so projects set up before 0.2 and teams
    /// that commit their configuration keep working. Otherwise the external file is used.
    pub fn load_for(
        paths: &AppPaths,
        project_slug: &str,
        project_root: &Path,
    ) -> ConfigResult<LoadedProjectConfig> {
        let repository = ProjectConfig::repository_path(project_root);
        let (path, source) = if repository.is_file() {
            (repository, ConfigSource::Repository)
        } else {
            let external = ProjectConfig::external_path(paths, project_slug);
            let source = if external.is_file() {
                ConfigSource::External
            } else {
                ConfigSource::Default
            };
            (external, source)
        };
        let (config, text) = read_toml::<ProjectConfig>(&path)?;
        Ok(LoadedProjectConfig {
            config,
            hash: text.map(|text| content_hash(&text)),
            source,
            path,
        })
    }

    /// Moves `.agent-runner/project.toml` to the external location, byte for byte, and
    /// removes `.agent-runner/` when nothing else is left in it. Returns the new path.
    /// Refuses to overwrite an existing external file.
    pub fn move_out_of_repository(
        paths: &AppPaths,
        project_slug: &str,
        project_root: &Path,
    ) -> ConfigResult<PathBuf> {
        let repository = ProjectConfig::repository_path(project_root);
        let external = ProjectConfig::external_path(paths, project_slug);
        if external.exists() {
            return Err(ConfigError::Write {
                path: external,
                source: std::io::ErrorKind::AlreadyExists.into(),
            });
        }
        let text = std::fs::read_to_string(&repository).map_err(|source| ConfigError::Read {
            path: repository.clone(),
            source,
        })?;
        write_atomic(&external, &text)?;
        std::fs::remove_file(&repository).map_err(|source| ConfigError::Write {
            path: repository.clone(),
            source,
        })?;
        let directory = project_root.join(PROJECT_CONFIG_DIR);
        let empty = std::fs::read_dir(&directory)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if empty {
            std::fs::remove_dir(&directory).map_err(|source| ConfigError::Write {
                path: directory,
                source,
            })?;
        }
        Ok(external)
    }

    pub fn save_to(&self, path: &Path) -> ConfigResult<String> {
        let text = self.to_toml();
        write_atomic(path, &text)?;
        Ok(content_hash(&text))
    }

    pub fn to_toml(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> ProjectConfig {
        ProjectConfig {
            verify: vec![VerificationCommand {
                name: "test".into(),
                run: "cargo test".into(),
                timeout_minutes: 10,
                required: true,
            }],
            ..ProjectConfig::default()
        }
    }

    #[test]
    fn external_configuration_is_used_and_needs_no_approval() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::rooted(&dir.path().join("home"));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).expect("mkdir");
        let absent = ProjectConfig::load_for(&paths, "demo", &root).expect("load");
        assert_eq!(absent.source, ConfigSource::Default);
        assert!(absent.hash.is_none() && absent.config.verify.is_empty());
        let hash = sample()
            .save_to(&ProjectConfig::external_path(&paths, "demo"))
            .expect("save");
        let loaded = ProjectConfig::load_for(&paths, "demo", &root).expect("load");
        assert_eq!(loaded.source, ConfigSource::External);
        assert_eq!(loaded.config, sample());
        assert_eq!(loaded.hash.as_deref(), Some(hash.as_str()));
        assert!(loaded.trusted(None));
        assert!(
            !root.join(PROJECT_CONFIG_DIR).exists(),
            "the repository is untouched"
        );
    }

    #[test]
    fn a_repository_file_wins_and_needs_approval() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::rooted(&dir.path().join("home"));
        let root = dir.path().join("repo");
        sample()
            .save_to(&ProjectConfig::external_path(&paths, "demo"))
            .expect("external");
        let hash = sample()
            .save_to(&ProjectConfig::repository_path(&root))
            .expect("repository");
        let loaded = ProjectConfig::load_for(&paths, "demo", &root).expect("load");
        assert_eq!(loaded.source, ConfigSource::Repository);
        assert!(!loaded.trusted(None));
        assert!(!loaded.trusted(Some("other")));
        assert!(loaded.trusted(Some(&hash)));
    }

    #[test]
    fn moving_out_keeps_the_content_and_removes_the_folder() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::rooted(&dir.path().join("home"));
        let root = dir.path().join("repo");
        let hash = sample()
            .save_to(&ProjectConfig::repository_path(&root))
            .expect("repository");
        let moved = ProjectConfig::move_out_of_repository(&paths, "demo", &root).expect("move");
        assert_eq!(moved, ProjectConfig::external_path(&paths, "demo"));
        assert!(!root.join(PROJECT_CONFIG_DIR).exists());
        let loaded = ProjectConfig::load_for(&paths, "demo", &root).expect("load");
        assert_eq!(loaded.source, ConfigSource::External);
        assert_eq!(loaded.hash.as_deref(), Some(hash.as_str()));
    }

    #[test]
    fn moving_out_keeps_other_files_and_never_overwrites() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::rooted(&dir.path().join("home"));
        let root = dir.path().join("repo");
        sample()
            .save_to(&ProjectConfig::repository_path(&root))
            .expect("repository");
        let other = root.join(PROJECT_CONFIG_DIR).join("notes.md");
        std::fs::write(&other, "keep").expect("write");
        ProjectConfig::default()
            .save_to(&ProjectConfig::external_path(&paths, "demo"))
            .expect("external");
        assert!(ProjectConfig::move_out_of_repository(&paths, "demo", &root).is_err());
        assert!(ProjectConfig::repository_path(&root).is_file());

        std::fs::remove_file(ProjectConfig::external_path(&paths, "demo")).expect("remove");
        ProjectConfig::move_out_of_repository(&paths, "demo", &root).expect("move");
        assert!(!ProjectConfig::repository_path(&root).exists());
        assert!(other.is_file());
    }
}
