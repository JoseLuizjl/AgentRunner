use std::path::{Path, PathBuf};

use agent_runner_config::{
    AppConfig, AppPaths, LoadedProjectConfig, ProjectConfig, normalize_path,
};
use agent_runner_core::Project;
use agent_runner_store::Store;

use crate::error::{CliError, CliResult};
use crate::output::Output;

pub struct App {
    pub paths: AppPaths,
    pub config: AppConfig,
    pub out: Output,
    project_ref: Option<String>,
    store: Option<Store>,
}

impl App {
    pub fn new(json: bool, project_ref: Option<String>) -> CliResult<App> {
        let paths = AppPaths::resolve()?;
        let config = AppConfig::load(&paths.config_file())?;
        Ok(App {
            paths,
            config,
            out: Output::new(json),
            project_ref,
            store: None,
        })
    }

    pub fn store(&mut self) -> CliResult<&mut Store> {
        if self.store.is_none() {
            let store = Store::open(&self.paths.database())?;
            self.store = Some(store);
        }
        self.store
            .as_mut()
            .ok_or_else(|| CliError::failure("database is not available"))
    }

    pub fn use_project(&mut self, reference: String) {
        self.project_ref = Some(reference);
    }

    pub fn project_config(&self, project: &Project) -> CliResult<LoadedProjectConfig> {
        Ok(ProjectConfig::load_for(
            &self.paths,
            &project.slug,
            std::path::Path::new(&project.root_path),
        )?)
    }

    pub fn project(&mut self) -> CliResult<Project> {
        match self.project_ref.clone() {
            Some(reference) => self.resolve_project(&reference),
            None => {
                let cwd = std::env::current_dir()?;
                let normalized = normalize_path(&cwd).unwrap_or(cwd);
                let path = normalized.to_string_lossy().to_string();
                self.store()?
                    .project_containing(&path)?
                    .ok_or_else(|| {
                        CliError::not_found(format!("{path} is not inside a registered project"))
                            .with_hint("register it with `agent-runner project add .` or pass --project <name>")
                    })
            }
        }
    }

    pub fn resolve_project(&mut self, reference: &str) -> CliResult<Project> {
        let candidate = Path::new(reference);
        if candidate.exists()
            && let Ok(normalized) = normalize_path(candidate)
        {
            let path = normalized.to_string_lossy().to_string();
            if let Some(project) = self.store()?.project_containing(&path)? {
                return Ok(project);
            }
        }
        Ok(self.store()?.find_project(reference)?)
    }

    pub fn require_dir(path: &Path) -> CliResult<PathBuf> {
        if !path.exists() {
            return Err(CliError::not_found(format!(
                "{} does not exist",
                path.display()
            )));
        }
        if !path.is_dir() {
            return Err(CliError::invalid(format!(
                "{} is not a directory",
                path.display()
            )));
        }
        Ok(normalize_path(path)?)
    }
}
