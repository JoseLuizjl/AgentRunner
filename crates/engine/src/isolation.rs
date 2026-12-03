use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_runner_config::AppPaths;
use agent_runner_core::{Project, Task};
use agent_runner_git::{Git, MergeOutcome};

use crate::{EngineError, EngineResult};

pub const INTEGRATION_BRANCH: &str = "agent-runner/integration";

pub fn task_branch(task: &Task) -> String {
    format!("agent-runner/{}", task.key.to_ascii_lowercase())
}

fn project_dir(paths: &AppPaths, project: &Project) -> PathBuf {
    paths.worktrees_dir().join(&project.slug)
}

pub fn slot_path(paths: &AppPaths, project: &Project, slot: u32) -> PathBuf {
    project_dir(paths, project).join(format!("slot-{slot}"))
}

fn integration_path(paths: &AppPaths, project: &Project) -> PathBuf {
    project_dir(paths, project).join("integration")
}

fn main_repository(project: &Project) -> EngineResult<Git> {
    Git::open(Path::new(&project.root_path)).map_err(|error| {
        EngineError::Invalid(format!(
            "isolated runs need a git repository at {}: {error}",
            project.root_path
        ))
    })
}

fn git_error(error: agent_runner_git::GitError) -> EngineError {
    EngineError::Invalid(error.to_string())
}

fn ensure_integration(paths: &AppPaths, project: &Project) -> EngineResult<Git> {
    let main = main_repository(project)?;
    if !main.branch_exists(INTEGRATION_BRANCH) {
        main.create_branch(INTEGRATION_BRANCH, "HEAD")
            .map_err(git_error)?;
    }
    let path = integration_path(paths, project);
    if !path.join(".git").exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        main.add_worktree(&path, Some(INTEGRATION_BRANCH), INTEGRATION_BRANCH)
            .map_err(git_error)?;
    }
    Git::open(&path).map_err(git_error)
}

pub fn prepare_slot(
    paths: &AppPaths,
    project: &Project,
    slot: u32,
    task: &Task,
) -> EngineResult<PathBuf> {
    let _lock = RepositoryLock::acquire(lock_path(paths, project))?;
    ensure_integration(paths, project)?;
    let main = main_repository(project)?;
    let path = slot_path(paths, project, slot);
    if !path.join(".git").exists() {
        main.add_worktree(&path, None, INTEGRATION_BRANCH)
            .map_err(git_error)?;
    }
    let slot_git = Git::open(&path).map_err(git_error)?;
    slot_git
        .switch_to(&task_branch(task), INTEGRATION_BRANCH)
        .map_err(git_error)?;
    Ok(path)
}

pub fn park(slot: &Path, message: &str) -> EngineResult<Option<String>> {
    let git = Git::open(slot).map_err(git_error)?;
    let saved = git.commit_all(message).map_err(git_error)?;
    git.detach_at(INTEGRATION_BRANCH).map_err(git_error)?;
    Ok(saved)
}

pub struct SlotGuard {
    lock: PathBuf,
    owner: String,
    pub slot: u32,
}

impl SlotGuard {
    pub fn acquire(
        paths: &AppPaths,
        project: &Project,
        owner: &str,
        preferred: u32,
        is_active: impl Fn(&str) -> bool,
    ) -> EngineResult<SlotGuard> {
        let directory = project_dir(paths, project);
        std::fs::create_dir_all(&directory)?;
        let mut candidates = vec![preferred.max(1)];
        candidates.extend((1..=64).filter(|slot| *slot != preferred.max(1)));
        for slot in candidates {
            let lock = directory.join(format!("slot-{slot}.lock"));
            let created = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock);
            let take = match created {
                Ok(_) => true,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let holder = std::fs::read_to_string(&lock).unwrap_or_default();
                    holder.trim() == owner || !is_active(holder.trim())
                }
                Err(error) => return Err(error.into()),
            };
            if take {
                std::fs::write(&lock, owner)?;
                return Ok(SlotGuard {
                    lock,
                    owner: owner.to_string(),
                    slot,
                });
            }
        }
        Err(EngineError::Invalid(
            "every isolated worktree slot is in use by an active run".into(),
        ))
    }
}

impl Drop for SlotGuard {
    fn drop(&mut self) {
        if std::fs::read_to_string(&self.lock).is_ok_and(|holder| holder.trim() == self.owner) {
            let _ = std::fs::remove_file(&self.lock);
        }
    }
}

fn lock_path(paths: &AppPaths, project: &Project) -> PathBuf {
    project_dir(paths, project).join("repository.lock")
}

struct RepositoryLock(PathBuf);

impl RepositoryLock {
    fn acquire(path: PathBuf) -> EngineResult<RepositoryLock> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let started = Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(RepositoryLock(path)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = std::fs::metadata(&path)
                        .and_then(|meta| meta.modified())
                        .is_ok_and(|modified| {
                            modified.elapsed().unwrap_or_default() > Duration::from_secs(600)
                        });
                    if stale {
                        let _ = std::fs::remove_file(&path);
                        continue;
                    }
                    if started.elapsed() > Duration::from_secs(600) {
                        return Err(EngineError::Invalid(format!(
                            "another run has held the repository lock for {INTEGRATION_BRANCH} for over ten minutes"
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
                Err(error) => return Err(error.into()),
            }
        }
    }
}

impl Drop for RepositoryLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub enum Integration {
    Merged(String),
    Conflict(Vec<String>),
}

pub fn integrate(
    paths: &AppPaths,
    project: &Project,
    slot: &Path,
    task: &Task,
    message: &str,
) -> EngineResult<Integration> {
    let branch = task_branch(task);
    let slot_git = Git::open(slot).map_err(git_error)?;
    slot_git.commit_all(message).map_err(git_error)?;
    let _lock = RepositoryLock::acquire(lock_path(paths, project))?;
    let integration = ensure_integration(paths, project)?;
    slot_git.detach_at(INTEGRATION_BRANCH).map_err(git_error)?;
    let outcome = integration
        .merge_no_ff(&branch, &format!("Merge {}: {}", task.key, task.title))
        .map_err(git_error)?;
    Ok(match outcome {
        MergeOutcome::Merged(sha) => {
            let _ = main_repository(project)?.delete_branch(&branch);
            Integration::Merged(sha)
        }
        MergeOutcome::Conflict(files) => Integration::Conflict(files),
    })
}
