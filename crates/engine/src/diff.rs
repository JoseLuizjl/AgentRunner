use std::path::Path;

use agent_runner_core::{Session, SessionStatus};
use agent_runner_git::{DiffFile, Git};
use agent_runner_store::Store;
use serde::Serialize;

use crate::EngineResult;

#[derive(Debug, Clone, Serialize)]
pub struct SessionDiff {
    /// Why no diff can be shown; `None` when `files` and `patch` hold the session's changes.
    pub unavailable: Option<String>,
    pub files: Vec<DiffFile>,
    pub patch: String,
    pub truncated: bool,
}

impl SessionDiff {
    fn unavailable(reason: impl Into<String>) -> SessionDiff {
        SessionDiff {
            unavailable: Some(reason.into()),
            files: Vec::new(),
            patch: String::new(),
            truncated: false,
        }
    }
}

/// The changes between the working trees recorded when the session started and ended. Isolated
/// worktrees share the project's object store, so the project root can read both trees after the
/// worktree is gone.
pub fn session_diff(
    store: &Store,
    session: &Session,
    max_bytes: usize,
) -> EngineResult<SessionDiff> {
    let Some(start) = session.start_tree.as_deref() else {
        return Ok(SessionDiff::unavailable(
            "Agent Runner didn't record the working tree for this session. It records one for task sessions it starts, from this version on.",
        ));
    };
    let Some(end) = session.end_tree.as_deref() else {
        return Ok(SessionDiff::unavailable(
            if session.status == SessionStatus::Running {
                "The session is still running. Its changes are shown when it ends."
            } else {
                "The working tree wasn't recorded when this session ended."
            },
        ));
    };
    let project = store.project(session.project_id)?;
    let Some(git) = Git::try_open(Path::new(&project.root_path)) else {
        return Ok(SessionDiff::unavailable(
            "The project directory is no longer a Git repository.",
        ));
    };
    match git.diff_trees(start, end, max_bytes) {
        Ok(diff) => Ok(SessionDiff {
            unavailable: None,
            files: diff.files,
            patch: diff.patch,
            truncated: diff.truncated,
        }),
        Err(_) => Ok(SessionDiff::unavailable(
            "The recorded working trees are no longer in the repository, for example after git gc pruned them.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use agent_runner_core::SessionOrigin;
    use agent_runner_process::{ProcessSpec, find_executable, run};
    use agent_runner_store::{NewProject, NewSession, SessionOutcome, Store};

    use super::session_diff;

    #[test]
    fn diffs_the_recorded_trees_and_explains_missing_ones() {
        if find_executable("git").is_none() {
            return;
        }
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path();
        let git_cmd = |args: &[&str]| {
            run(&ProcessSpec::new("git").args(args.iter().copied()).cwd(path)).expect("git");
        };
        git_cmd(&["init", "-q", "-b", "main"]);
        std::fs::write(path.join("lib.rs"), "fn one() {}\n").expect("write");
        let git = agent_runner_git::Git::open(path).expect("open");
        let start = git.working_tree_id().expect("start");
        std::fs::write(path.join("lib.rs"), "fn one() {}\nfn two() {}\n").expect("write");
        let end = git.working_tree_id().expect("end");

        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "diff".into(),
                slug: Some("diff".into()),
                root_path: path.to_string_lossy().to_string(),
                ..Default::default()
            })
            .expect("project");
        let mut new_session = |start_tree: Option<String>| {
            store
                .create_session(&NewSession {
                    project_id: project.id,
                    run_id: None,
                    task_id: None,
                    provider: "codex".into(),
                    model: None,
                    origin: SessionOrigin::AgentRunner,
                    objective: None,
                    attempt: 1,
                    log_path: None,
                    native_session_id: None,
                    start_tree,
                })
                .expect("session")
        };
        let recorded = new_session(Some(start.clone()));
        let legacy = new_session(None);
        let recorded = store
            .finish_session(
                &recorded.id,
                &SessionOutcome {
                    end_tree: Some(end),
                    ..Default::default()
                },
            )
            .expect("finish");

        let diff = session_diff(&store, &recorded, 100_000).expect("diff");
        assert!(diff.unavailable.is_none());
        assert_eq!(diff.files.len(), 1);
        assert_eq!(diff.files[0].path, "lib.rs");
        assert_eq!(diff.files[0].additions, Some(1));
        assert!(diff.patch.contains("+fn two() {}"));

        let running =
            session_diff(&store, &store.session(&legacy.id).expect("s"), 100).expect("diff");
        assert!(running.unavailable.is_some() && running.files.is_empty());
    }
}
