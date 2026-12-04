use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_runner_config::AppPaths;
use agent_runner_core::{Project, Task};
use agent_runner_git::{Git, MergeOutcome};

use crate::{EngineError, EngineResult};

/// Branch used by isolated runs before 0.2. It is never created any more; existing ones are
/// left alone so their history stays recoverable.
pub const LEGACY_INTEGRATION_BRANCH: &str = "agent-runner/integration";
pub const TASK_REF_PREFIX: &str = "refs/agent-runner/tasks/";
pub const RESCUE_REF_PREFIX: &str = "refs/agent-runner/rescued/";

pub fn task_ref(task: &Task) -> String {
    format!("{TASK_REF_PREFIX}{}", task.key.to_ascii_lowercase())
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

const CONVENTIONAL: &[&str] = &[
    "feat", "fix", "docs", "refactor", "perf", "test", "chore", "build", "ci", "style",
];

/// Lowercase words joined by dashes, cut at a word boundary.
pub fn slugify(text: &str, max_len: usize) -> String {
    let mut slug = String::new();
    for word in text
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
    {
        let word = word.to_ascii_lowercase();
        if !slug.is_empty() && slug.len() + 1 + word.len() > max_len {
            break;
        }
        if !slug.is_empty() {
            slug.push('-');
        }
        slug.push_str(&word[..word.len().min(max_len)]);
    }
    slug
}

/// Names a branch the way the repository already names them: `feat/x` when it uses
/// Conventional Commit types, `feature/x` for Git Flow style prefixes, and a bare slug when
/// branches have no prefixes. `kind` is a Conventional Commit type such as `feat` or `fix`.
pub fn conventional_branch_name(existing: &[String], kind: &str, title: &str) -> String {
    let slug = slugify(title, 48);
    let slug = if slug.is_empty() { "work".into() } else { slug };
    let prefixes: Vec<&str> = existing
        .iter()
        .filter_map(|name| name.split_once('/').map(|(prefix, _)| prefix))
        .filter(|prefix| *prefix != "agent-runner")
        .collect();
    let count = |names: &[&str]| prefixes.iter().filter(|p| names.contains(p)).count();
    let conventional = count(CONVENTIONAL);
    let flow = count(&["feature", "bugfix", "hotfix"]);
    let topic_branches = existing
        .iter()
        .filter(|name| !["main", "master", "develop", "trunk", "HEAD"].contains(&name.as_str()))
        .filter(|name| !name.starts_with("agent-runner/"))
        .count();
    if prefixes.is_empty() && topic_branches >= 2 {
        return slug;
    }
    let prefix = if flow > conventional {
        match kind {
            "fix" => "bugfix",
            "feat" => "feature",
            other => other,
        }
    } else {
        kind
    };
    format!("{prefix}/{slug}")
}

/// Picks the branch an isolated run integrates verified tasks into. A name already used by an
/// earlier run of this project is reused so related work stays on one branch; a name taken by
/// someone else gets a numeric suffix instead of being merged into.
pub fn choose_target_branch(
    project: &Project,
    kind: &str,
    title: &str,
    earlier_targets: &[String],
) -> EngineResult<String> {
    let main = main_repository(project)?;
    let existing = main.all_branch_names().map_err(git_error)?;
    let base = conventional_branch_name(&existing, kind, title);
    let mut candidate = base.clone();
    let mut suffix = 2;
    while existing.contains(&candidate) && !earlier_targets.contains(&candidate) {
        candidate = format!("{base}-{suffix}");
        suffix += 1;
    }
    Ok(candidate)
}

fn ensure_integration(paths: &AppPaths, project: &Project, target: &str) -> EngineResult<Git> {
    let main = main_repository(project)?;
    if !main.branch_exists(target) {
        main.create_branch(target, "HEAD").map_err(git_error)?;
    }
    let path = integration_path(paths, project);
    let canonical = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let ours = canonical(&path);
    if let Some(elsewhere) = main
        .worktrees()
        .map_err(git_error)?
        .into_iter()
        .find(|tree| {
            tree.branch.as_deref() == Some(target) && canonical(Path::new(&tree.path)) != ours
        })
    {
        return Err(EngineError::Invalid(format!(
            "branch {target} is checked out at {}; isolated runs integrate into a branch that is not checked out elsewhere (pass another --branch or switch that checkout away)",
            elsewhere.path
        )));
    }
    if !path.join(".git").exists() {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        main.add_worktree(&path, Some(target), target)
            .map_err(git_error)?;
    }
    let integration = Git::open(&path).map_err(git_error)?;
    if integration.current_branch().as_deref() != Some(target) {
        integration.switch_to(target, target).map_err(git_error)?;
    }
    Ok(integration)
}

pub struct PreparedSlot {
    pub path: PathBuf,
    /// Ref holding changes found in the slot from an earlier, interrupted session.
    pub rescued: Option<String>,
    pub resumed_from_ref: bool,
}

/// Saves anything in the slot that isn't already reachable from the target branch or a task
/// ref, so resetting the slot can never discard work.
fn rescue(slot: &Git, target: &str) -> EngineResult<Option<String>> {
    let dirty = slot.status().map_err(git_error)?.is_dirty();
    if dirty {
        slot.commit_all("wip: changes found in the worktree before the next session")
            .map_err(git_error)?;
    }
    let Some(head) = slot.head() else {
        return Ok(None);
    };
    if slot.is_ancestor(&head, target) {
        return Ok(None);
    }
    let preserved = slot
        .refs_under("refs/agent-runner/")
        .map_err(git_error)?
        .iter()
        .any(|(_, sha)| slot.is_ancestor(&head, sha));
    if preserved {
        return Ok(None);
    }
    let name = format!(
        "{RESCUE_REF_PREFIX}{}",
        chrono::Utc::now().format("%Y%m%dT%H%M%S%.3f")
    );
    slot.update_ref(&name, &head).map_err(git_error)?;
    Ok(Some(name))
}

pub fn prepare_slot(
    paths: &AppPaths,
    project: &Project,
    slot: u32,
    task: &Task,
    target: &str,
) -> EngineResult<PreparedSlot> {
    let _lock = RepositoryLock::acquire(lock_path(paths, project))?;
    ensure_integration(paths, project, target)?;
    let main = main_repository(project)?;
    let path = slot_path(paths, project, slot);
    if !path.join(".git").exists() {
        main.add_worktree(&path, None, target).map_err(git_error)?;
    }
    let slot_git = Git::open(&path).map_err(git_error)?;
    let rescued = rescue(&slot_git, target)?;
    let reference = task_ref(task);
    let resumed_from_ref = slot_git.resolve(&reference).is_some();
    let start = if resumed_from_ref {
        reference.as_str()
    } else {
        target
    };
    slot_git.detach_at(start).map_err(git_error)?;
    Ok(PreparedSlot {
        path,
        rescued,
        resumed_from_ref,
    })
}

/// Commits the slot's changes and records them under the task's hidden ref, then resets the
/// slot to the target branch. Returns the saved commit.
pub fn park(slot: &Path, task: &Task, target: &str, message: &str) -> EngineResult<Option<String>> {
    let git = Git::open(slot).map_err(git_error)?;
    git.commit_all(message).map_err(git_error)?;
    let saved = match git.head() {
        Some(head) if !git.is_ancestor(&head, target) => {
            git.update_ref(&task_ref(task), &head).map_err(git_error)?;
            Some(head)
        }
        _ => None,
    };
    git.detach_at(target).map_err(git_error)?;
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
                        return Err(EngineError::Invalid(
                            "another run has held this project's repository lock for over ten minutes".into(),
                        ));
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

/// Squashes a verified task's work into the target branch as one commit. The work is saved
/// under the task's ref first and the ref is only removed once the commit exists.
pub fn integrate(
    paths: &AppPaths,
    project: &Project,
    slot: &Path,
    task: &Task,
    target: &str,
    message: &str,
) -> EngineResult<Integration> {
    let slot_git = Git::open(slot).map_err(git_error)?;
    slot_git.commit_all(message).map_err(git_error)?;
    let head = slot_git
        .head()
        .ok_or_else(|| EngineError::Invalid("the isolated worktree has no commit".into()))?;
    let reference = task_ref(task);
    slot_git.update_ref(&reference, &head).map_err(git_error)?;
    let _lock = RepositoryLock::acquire(lock_path(paths, project))?;
    let integration = ensure_integration(paths, project, target)?;
    slot_git.detach_at(target).map_err(git_error)?;
    let outcome = integration
        .squash_merge(&reference, message)
        .map_err(git_error)?;
    Ok(match outcome {
        MergeOutcome::Merged(sha) => {
            let _ = integration.delete_ref(&reference);
            Integration::Merged(sha)
        }
        MergeOutcome::Conflict(files) => Integration::Conflict(files),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|name| name.to_string()).collect()
    }

    #[test]
    fn branch_names_follow_the_repository() {
        let conventional = names(&["main", "feat/38-computer-use", "fix/41-voice"]);
        assert_eq!(
            conventional_branch_name(&conventional, "feat", "Restore provider sessions!"),
            "feat/restore-provider-sessions"
        );
        let flow = names(&["develop", "feature/login", "bugfix/crash", "feature/search"]);
        assert_eq!(
            conventional_branch_name(&flow, "fix", "Windows credential access"),
            "bugfix/windows-credential-access"
        );
        let plain = names(&["main", "login-page", "search"]);
        assert_eq!(
            conventional_branch_name(&plain, "feat", "Task scheduler"),
            "task-scheduler"
        );
        assert_eq!(
            conventional_branch_name(&names(&["main"]), "docs", "Provider integration"),
            "docs/provider-integration"
        );
        let legacy_only = names(&["main", "agent-runner/hel-1", "agent-runner/integration"]);
        assert_eq!(
            conventional_branch_name(&legacy_only, "feat", "Phase 1"),
            "feat/phase-1",
            "Agent Runner's own legacy branches are not a convention"
        );
    }

    #[test]
    fn slugs_stop_at_word_boundaries() {
        assert_eq!(
            slugify("Audit Helix and build the implementation matrix", 24),
            "audit-helix-and-build"
        );
        assert_eq!(slugify("  ---  ", 10), "");
    }
}
