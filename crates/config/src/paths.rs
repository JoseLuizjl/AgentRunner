use std::path::{Path, PathBuf};

use crate::{ConfigError, ConfigResult};

pub const HOME_ENV: &str = "AGENT_RUNNER_HOME";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> ConfigResult<AppPaths> {
        if let Some(home) = std::env::var_os(HOME_ENV).filter(|value| !value.is_empty()) {
            return Ok(AppPaths::rooted(Path::new(&home)));
        }
        let dirs =
            directories::ProjectDirs::from("", "", "AgentRunner").ok_or(ConfigError::NoHome)?;
        Ok(AppPaths {
            data_dir: dirs.data_local_dir().to_path_buf(),
            config_dir: dirs.config_dir().to_path_buf(),
        })
    }

    pub fn rooted(root: &Path) -> AppPaths {
        AppPaths {
            data_dir: root.to_path_buf(),
            config_dir: root.join("config"),
        }
    }

    pub fn database(&self) -> PathBuf {
        self.data_dir.join("database").join("agent-runner.db")
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.data_dir.join("logs")
    }

    pub fn worktrees_dir(&self) -> PathBuf {
        self.data_dir.join("worktrees")
    }

    pub fn sessions_dir(&self) -> PathBuf {
        self.data_dir.join("sessions")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    pub fn reports_dir(&self) -> PathBuf {
        self.data_dir.join("reports")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.data_dir.join("run")
    }

    pub fn daemon_lock(&self) -> PathBuf {
        self.run_dir().join("daemon.lock")
    }

    pub fn dashboard_state(&self) -> PathBuf {
        self.run_dir().join("dashboard.json")
    }
}

pub fn normalize_path(path: &Path) -> std::io::Result<PathBuf> {
    let canonical = std::fs::canonicalize(path)?;
    Ok(strip_verbatim_prefix(&canonical))
}

pub fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub fn path_key(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    if cfg!(windows) {
        text.replace('/', "\\")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_windows_verbatim_prefixes() {
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\C:\work\repo")),
            PathBuf::from(r"C:\work\repo")
        );
        assert_eq!(
            strip_verbatim_prefix(Path::new(r"\\?\UNC\server\share")),
            PathBuf::from(r"\\server\share")
        );
    }

    #[test]
    fn normalizes_existing_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("a");
        std::fs::create_dir(&nested).expect("mkdir");
        let normalized = normalize_path(&nested.join("..").join("a")).expect("normalize");
        assert!(normalized.ends_with("a"));
        assert!(!normalized.to_string_lossy().starts_with(r"\\?\"));
    }

    #[test]
    fn rooted_paths_stay_inside_root() {
        let root = Path::new("/tmp/ar-test");
        let paths = AppPaths::rooted(root);
        for path in [
            paths.database(),
            paths.config_file(),
            paths.logs_dir(),
            paths.sessions_dir(),
            paths.daemon_lock(),
        ] {
            assert!(path.starts_with(root));
        }
    }
}
