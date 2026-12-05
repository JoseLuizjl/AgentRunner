use std::path::Path;

use agent_runner_core::{Project, ProjectState, Workspace};
use agent_runner_discovery::{
    DetectedProject, WalkOptions, discover_documents, inspect_project, scan_workspace,
};
use agent_runner_store::{NewComponent, NewDocument, NewProject, Store, StoreError};
use serde::Serialize;

use crate::{EngineError, EngineResult};

#[derive(Debug, Clone, Serialize)]
pub struct IndexReport {
    pub components: usize,
    pub documents_indexed: usize,
    pub documents_unchanged: usize,
    pub documents_removed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RegisterOutcome {
    pub project: Project,
    pub created: bool,
    pub index: IndexReport,
}

#[derive(Debug, Clone, Serialize)]
pub struct RelocationCandidate {
    pub project: String,
    pub previous_path: String,
    pub candidate_path: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WorkspaceScan {
    pub workspace: String,
    pub added: Vec<Project>,
    pub updated: Vec<Project>,
    pub missing: Vec<Project>,
    pub relocation_candidates: Vec<RelocationCandidate>,
    pub issues: Vec<String>,
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy().to_string()
}

pub fn sync_detection(
    store: &mut Store,
    project: &Project,
    detected: &DetectedProject,
) -> EngineResult<IndexReport> {
    store.update_project_detection(
        project.id,
        &detected.stack,
        &detected.profiles,
        detected.description.as_deref(),
    )?;
    let components: Vec<NewComponent> = detected
        .components
        .iter()
        .map(|component| NewComponent {
            path: component.relative_path.clone(),
            name: component.name.clone(),
            kind: component.kind,
            stack: component.stack.clone(),
            vcs_remote: component.remote.clone(),
        })
        .collect();
    store.replace_components(project.id, &components)?;
    index_documents(store, project, components.len())
}

pub fn index_documents(
    store: &mut Store,
    project: &Project,
    components: usize,
) -> EngineResult<IndexReport> {
    let root = Path::new(&project.root_path);
    let documents = discover_documents(root, &[]);
    let mut indexed = 0;
    let mut unchanged = 0;
    let mut keep = Vec::with_capacity(documents.len());
    for document in documents {
        keep.push(document.relative_path.clone());
        let changed = store.upsert_document(
            project.id,
            &NewDocument {
                path: document.relative_path,
                kind: document.kind,
                trust: document.trust,
                title: document.title,
                size_bytes: document.size_bytes,
                content_hash: document.content_hash,
                modified_at: document.modified_at,
                body: document.body,
            },
        )?;
        if changed {
            indexed += 1;
        } else {
            unchanged += 1;
        }
    }
    let removed = store.prune_documents(project.id, &keep)?;
    Ok(IndexReport {
        components,
        documents_indexed: indexed,
        documents_unchanged: unchanged,
        documents_removed: removed,
    })
}

pub fn register_project(
    store: &mut Store,
    root: &Path,
    workspace_id: Option<i64>,
    name: Option<&str>,
) -> EngineResult<RegisterOutcome> {
    let detected = inspect_project(root, &[])?;
    register_detected(store, &detected, workspace_id, name)
}

fn register_detected(
    store: &mut Store,
    detected: &DetectedProject,
    workspace_id: Option<i64>,
    name: Option<&str>,
) -> EngineResult<RegisterOutcome> {
    let root = path_text(&detected.root);
    let (project, created) = match store.project_by_path(&root)? {
        Some(existing) => (existing, false),
        None => {
            if let Some(containing) = store.project_containing(&root)? {
                return Err(EngineError::Invalid(format!(
                    "{root} is inside the registered project '{}'; it is tracked as one of its components",
                    containing.slug
                )));
            }
            let project = store.insert_project(&NewProject {
                name: name
                    .map(str::to_string)
                    .unwrap_or_else(|| detected.name.clone()),
                root_path: root.clone(),
                workspace_id,
                description: detected.description.clone(),
                profiles: detected.profiles.clone(),
                stack: detected.stack.clone(),
                key: None,
                slug: None,
            })?;
            (project, true)
        }
    };
    let index = sync_detection(store, &project, detected)?;
    Ok(RegisterOutcome {
        project: store.project(project.id)?,
        created,
        index,
    })
}

pub fn refresh_project(store: &mut Store, project: &Project) -> EngineResult<IndexReport> {
    let root = Path::new(&project.root_path);
    if !root.is_dir() {
        store.set_project_state(project.id, ProjectState::Missing)?;
        return Err(EngineError::NotFound(format!(
            "{} no longer exists; use `agent-runner project move {} <new-path>` if it was moved",
            project.root_path, project.slug
        )));
    }
    let detected = inspect_project(root, &[])?;
    sync_detection(store, project, &detected)
}

/// Archiving and removal wait for runs to finish, so no worker is left writing to a project that
/// disappeared from under it.
fn ensure_no_unfinished_runs(store: &Store, project: &Project, action: &str) -> EngineResult<()> {
    let unfinished = store
        .list_runs(Some(project.id), &[], usize::MAX)?
        .into_iter()
        .filter(|run| !run.status.is_finished())
        .count();
    if unfinished > 0 {
        return Err(EngineError::Store(StoreError::Conflict(format!(
            "{} has {unfinished} unfinished run(s); stop them with `agent-runner stop` before you {action} it",
            project.slug
        ))));
    }
    Ok(())
}

/// Hides a project from lists and the daemon and stops it from starting runs. Its tasks, memory
/// and history stay as they are.
pub fn archive_project(store: &mut Store, project: &Project) -> EngineResult<Project> {
    ensure_no_unfinished_runs(store, project, "archive")?;
    store.set_project_state(project.id, ProjectState::Archived)?;
    Ok(store.project(project.id)?)
}

pub fn restore_project(store: &mut Store, project: &Project) -> EngineResult<Project> {
    if project.state != ProjectState::Archived {
        return Err(EngineError::Invalid(format!(
            "{} is not archived",
            project.slug
        )));
    }
    let state = if Path::new(&project.root_path).is_dir() {
        ProjectState::Active
    } else {
        ProjectState::Missing
    };
    store.set_project_state(project.id, state)?;
    Ok(store.project(project.id)?)
}

/// Deletes the project's records from Agent Runner. Files in the project folder are never touched.
pub fn remove_project(store: &mut Store, project: &Project) -> EngineResult<()> {
    ensure_no_unfinished_runs(store, project, "remove")?;
    Ok(store.remove_project(project.id)?)
}

pub fn reconcile_missing(store: &mut Store) -> EngineResult<Vec<Project>> {
    let mut missing = Vec::new();
    for project in store.list_projects()? {
        let exists = Path::new(&project.root_path).is_dir();
        match (exists, project.state) {
            (false, ProjectState::Active) => {
                store.set_project_state(project.id, ProjectState::Missing)?;
                missing.push(store.project(project.id)?);
            }
            (false, ProjectState::Missing) => missing.push(project),
            (true, ProjectState::Missing) => {
                store.set_project_state(project.id, ProjectState::Active)?
            }
            _ => {}
        }
    }
    Ok(missing)
}

pub fn scan(store: &mut Store, workspace: &Workspace) -> EngineResult<WorkspaceScan> {
    let options = WalkOptions {
        max_depth: workspace.max_depth,
        exclusions: workspace.exclusions.clone(),
        ..WalkOptions::default()
    };
    let report = scan_workspace(Path::new(&workspace.path), &options)?;
    let missing = reconcile_missing(store)?;
    let mut added = Vec::new();
    let mut updated = Vec::new();
    let mut issues: Vec<String> = report
        .issues
        .iter()
        .map(|(path, reason)| format!("{}: {reason}", path.display()))
        .collect();
    let mut relocation_candidates = Vec::new();
    for detected in &report.projects {
        let root = path_text(&detected.root);
        if store.project_by_path(&root)?.is_none()
            && let Some(previous) = missing.iter().find(|project| {
                detected.remote.is_some()
                    && store
                        .list_components(project.id)
                        .map(|components| {
                            components.iter().any(|c| c.vcs_remote == detected.remote)
                        })
                        .unwrap_or(false)
            })
        {
            relocation_candidates.push(RelocationCandidate {
                project: previous.slug.clone(),
                previous_path: previous.root_path.clone(),
                candidate_path: root.clone(),
            });
            continue;
        }
        match register_detected(store, detected, Some(workspace.id), None) {
            Ok(outcome) if outcome.created => added.push(outcome.project),
            Ok(outcome) => updated.push(outcome.project),
            Err(EngineError::Invalid(message)) => issues.push(message),
            Err(error) => return Err(error),
        }
    }
    store.mark_workspace_scanned(workspace.id)?;
    Ok(WorkspaceScan {
        workspace: workspace.path.clone(),
        added,
        updated,
        missing,
        relocation_candidates,
        issues,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(path, contents).expect("write");
    }

    #[test]
    fn archived_projects_keep_their_data_and_start_no_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(dir.path(), "shop/README.md", "# Shop");
        let mut store = Store::open_in_memory().expect("store");
        let project = register_project(&mut store, &dir.path().join("shop"), None, None)
            .expect("register")
            .project;
        let task = store
            .create_task(
                project.id,
                &agent_runner_store::NewTask::titled("Take payments"),
            )
            .expect("task");
        let request = crate::run::RunRequest {
            provider: "codex".into(),
            scope: Default::default(),
            budget: Default::default(),
            workflow: "default".into(),
            mode: agent_runner_core::ExecutionMode::Task,
            allow_provider_fallback: false,
        };
        let run = crate::run::create_run(&mut store, &project, &request).expect("run");
        assert!(
            matches!(
                archive_project(&mut store, &project),
                Err(EngineError::Store(StoreError::Conflict(_)))
            ),
            "a queued run blocks archiving"
        );
        assert!(remove_project(&mut store, &project).is_err());
        store
            .finish_run(
                &run.id,
                agent_runner_core::RunStatus::Stopped,
                agent_runner_core::ExitReason::StopRequested,
            )
            .expect("finish");

        let archived = archive_project(&mut store, &project).expect("archive");
        assert_eq!(archived.state, ProjectState::Archived);
        assert!(matches!(
            crate::run::create_run(&mut store, &archived, &request),
            Err(EngineError::Invalid(_))
        ));
        assert_eq!(
            store.task(task.id).expect("task kept").title,
            "Take payments"
        );

        let restored = restore_project(&mut store, &archived).expect("restore");
        assert_eq!(restored.state, ProjectState::Active);
        assert!(restore_project(&mut store, &restored).is_err());
        remove_project(&mut store, &restored).expect("remove");
        assert!(store.project(project.id).is_err());
        assert!(dir.path().join("shop/README.md").exists(), "files stay");
    }

    #[test]
    fn scans_are_idempotent_and_detect_missing_projects() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(root, "alpha/Cargo.toml", "[package]\nname = \"alpha\"");
        write(
            root,
            "alpha/README.md",
            "# Alpha\n\nAlpha does things well.",
        );
        write(root, "beta/package.json", "{}");
        let mut store = Store::open_in_memory().expect("store");
        let workspace_path = agent_runner_config::normalize_path(root).expect("normalize");
        let workspace = store
            .add_workspace(&path_text(&workspace_path), "work", 4, &[])
            .expect("workspace");
        let first = scan(&mut store, &workspace).expect("first scan");
        assert_eq!(first.added.len(), 2);
        let second = scan(&mut store, &workspace).expect("second scan");
        assert_eq!(second.added.len(), 0);
        assert_eq!(second.updated.len(), 2);
        std::fs::remove_dir_all(root.join("beta")).expect("remove");
        let third = scan(&mut store, &workspace).expect("third scan");
        assert_eq!(third.missing.len(), 1);
        assert_eq!(third.missing[0].state, ProjectState::Missing);
        let alpha = store.find_project("alpha").expect("alpha");
        let documents = store.list_documents(alpha.id, None).expect("documents");
        assert_eq!(documents.len(), 1);
    }

    #[test]
    fn nested_paths_are_not_registered_as_separate_projects() {
        let dir = tempfile::tempdir().expect("tempdir");
        write(
            dir.path(),
            "outer/Cargo.toml",
            "[package]\nname = \"outer\"",
        );
        write(dir.path(), "outer/inner/package.json", "{}");
        let mut store = Store::open_in_memory().expect("store");
        register_project(&mut store, &dir.path().join("outer"), None, None).expect("outer");
        let error = register_project(&mut store, &dir.path().join("outer/inner"), None, None)
            .expect_err("nested");
        assert!(error.to_string().contains("inside the registered project"));
    }
}
