use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use agent_runner_config::{AppPaths, ProjectConfig};
use agent_runner_core::{DocumentKind, Project, Task, TaskStatus};
use agent_runner_store::{Store, TaskFilter};
use serde_json::json;

use crate::EngineResult;

fn checkbox(task: &Task) -> &'static str {
    match task.status {
        TaskStatus::Completed => "[x]",
        TaskStatus::Cancelled => "[-]",
        _ => "[ ]",
    }
}

pub fn render_project_md(
    store: &Store,
    paths: &AppPaths,
    project: &Project,
) -> EngineResult<String> {
    let mut out = String::new();
    let _ = writeln!(out, "# {}\n", project.name);
    if let Some(description) = &project.description {
        let _ = writeln!(out, "{description}\n");
    }
    let _ = writeln!(out, "- Key: `{}`", project.key);
    let _ = writeln!(out, "- Operating mode: {}", project.mode);
    let _ = writeln!(out, "- Organization level: {}", project.org_level);
    if !project.stack.is_empty() {
        let _ = writeln!(out, "- Stack: {}", project.stack.join(", "));
    }
    if !project.profiles.is_empty() {
        let profiles: Vec<&str> = project.profiles.iter().map(|p| p.as_str()).collect();
        let _ = writeln!(out, "- Profiles: {}", profiles.join(", "));
    }
    let components = store.list_components(project.id)?;
    if !components.is_empty() {
        let _ = writeln!(out, "\n## Components\n");
        for component in components {
            let path = if component.path.is_empty() {
                ".".to_string()
            } else {
                component.path
            };
            let _ = writeln!(out, "- `{path}` ({})", component.kind);
        }
    }
    let config = ProjectConfig::load_for(paths, &project.slug, Path::new(&project.root_path))
        .map(|loaded| loaded.config)
        .unwrap_or_default();
    if !config.verify.is_empty() {
        let _ = writeln!(out, "\n## Verification\n");
        for command in &config.verify {
            let _ = writeln!(out, "- {}: `{}`", command.name, command.run);
        }
    }
    let instructions = store.list_documents(project.id, Some(DocumentKind::Instructions))?;
    if !instructions.is_empty() {
        let _ = writeln!(out, "\n## Agent instructions\n");
        for document in instructions {
            let _ = writeln!(out, "- `{}`", document.path);
        }
    }
    Ok(out)
}

pub fn render_roadmap_md(store: &Store, project: &Project) -> EngineResult<String> {
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let milestones = store.list_milestones(project.id)?;
    let mut out = format!("# {} roadmap\n", project.name);
    let mut grouped: HashMap<Option<i64>, Vec<&Task>> = HashMap::new();
    for task in &tasks {
        grouped.entry(task.milestone_id).or_default().push(task);
    }
    for milestone in &milestones {
        let _ = writeln!(out, "\n## {} — {}\n", milestone.key, milestone.title);
        if let Some(description) = &milestone.description {
            let _ = writeln!(out, "{description}\n");
        }
        for task in grouped.remove(&Some(milestone.id)).unwrap_or_default() {
            let _ = writeln!(out, "- {} {} {}", checkbox(task), task.key, task.title);
        }
    }
    if let Some(backlog) = grouped.remove(&None) {
        let _ = writeln!(out, "\n## Backlog\n");
        for task in backlog {
            let _ = writeln!(out, "- {} {} {}", checkbox(task), task.key, task.title);
        }
    }
    Ok(out)
}

pub fn render_progress_md(store: &Store, project: &Project) -> EngineResult<String> {
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let total = tasks.len();
    let completed = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Completed)
        .count();
    let verified = tasks
        .iter()
        .filter(|t| t.completion_source == Some(agent_runner_core::CompletionSource::Verified))
        .count();
    let mut out = format!("# {} progress\n\n", project.name);
    let _ = writeln!(
        out,
        "- Tasks: {completed} of {total} completed ({verified} with verification evidence)"
    );
    for status in [
        TaskStatus::Running,
        TaskStatus::Blocked,
        TaskStatus::Failed,
        TaskStatus::Waiting,
    ] {
        let count = tasks.iter().filter(|t| t.status == status).count();
        if count > 0 {
            let _ = writeln!(out, "- {status}: {count}");
        }
    }
    let blocked: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Blocked)
        .collect();
    if !blocked.is_empty() {
        let _ = writeln!(out, "\n## Blockers\n");
        for task in blocked {
            let reason = task
                .blocked_reason
                .clone()
                .unwrap_or_else(|| "no reason recorded".into());
            let _ = writeln!(out, "- {} {} — {reason}", task.key, task.title);
        }
    }
    let mut done: Vec<&Task> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Completed)
        .collect();
    done.sort_by_key(|task| std::cmp::Reverse(task.completed_at));
    if !done.is_empty() {
        let _ = writeln!(out, "\n## Recently completed\n");
        for task in done.into_iter().take(15) {
            let source = task
                .completion_source
                .map(|s| s.to_string())
                .unwrap_or_default();
            let _ = writeln!(out, "- {} {} ({source})", task.key, task.title);
        }
    }
    let verifications = store.verifications(project.id, None, 10)?;
    if !verifications.is_empty() {
        let _ = writeln!(out, "\n## Latest verification results\n");
        for verification in verifications {
            let status = if verification.passed {
                "passed"
            } else {
                "failed"
            };
            let _ = writeln!(
                out,
                "- {} `{}` {status} at {}",
                verification.gate,
                verification.command,
                verification.created_at.format("%Y-%m-%d %H:%M UTC")
            );
        }
    }
    Ok(out)
}

pub fn render_checkpoint_md(store: &Store, project: &Project) -> EngineResult<String> {
    let checkpoints = store.checkpoints(project.id, None, 5)?;
    let mut out = format!("# {} checkpoints\n", project.name);
    if checkpoints.is_empty() {
        out.push_str("\nNo checkpoints recorded yet.\n");
    }
    for checkpoint in checkpoints {
        let _ = writeln!(
            out,
            "\n## {}\n",
            checkpoint.created_at.format("%Y-%m-%d %H:%M UTC")
        );
        let _ = writeln!(out, "{}", checkpoint.summary);
        if let Some(head) = checkpoint.git_head {
            let dirty = if checkpoint.git_dirty {
                " (uncommitted changes)"
            } else {
                ""
            };
            let _ = writeln!(out, "\nGit: `{head}`{dirty}");
        }
    }
    Ok(out)
}

pub fn tasks_json(store: &Store, project: &Project) -> EngineResult<serde_json::Value> {
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let keys: HashMap<i64, String> = tasks.iter().map(|t| (t.id, t.key.clone())).collect();
    let mut dependencies: HashMap<i64, Vec<String>> = HashMap::new();
    for (task, depends_on) in store.dependencies(project.id)? {
        if let Some(key) = keys.get(&depends_on) {
            dependencies.entry(task).or_default().push(key.clone());
        }
    }
    let records: Vec<serde_json::Value> = tasks
        .iter()
        .map(|task| {
            let mut value = serde_json::to_value(task).unwrap_or_default();
            value["dependencies"] = json!(dependencies.get(&task.id).cloned().unwrap_or_default());
            value
        })
        .collect();
    Ok(json!({ "schema": "agent-runner.tasks/v1", "project": project.slug, "tasks": records }))
}

pub fn features_json(store: &Store, project: &Project) -> EngineResult<serde_json::Value> {
    let mut features = Vec::new();
    for feature in store.list_features(project.id)? {
        let evidence = store.feature_evidence(feature.id)?;
        let mut value = serde_json::to_value(&feature).unwrap_or_default();
        value["evidence"] = serde_json::to_value(evidence).unwrap_or_default();
        features.push(value);
    }
    Ok(
        json!({ "schema": "agent-runner.features/v1", "project": project.slug, "features": features }),
    )
}

pub fn export_project(
    store: &Store,
    paths: &AppPaths,
    project: &Project,
    directory: &Path,
) -> EngineResult<Vec<PathBuf>> {
    std::fs::create_dir_all(directory)?;
    let files: Vec<(&str, String)> = vec![
        ("PROJECT.md", render_project_md(store, paths, project)?),
        ("ROADMAP.md", render_roadmap_md(store, project)?),
        ("PROGRESS.md", render_progress_md(store, project)?),
        ("CHECKPOINT.md", render_checkpoint_md(store, project)?),
        (
            "TASKS.json",
            serde_json::to_string_pretty(&tasks_json(store, project)?).unwrap_or_default(),
        ),
        (
            "FEATURES.json",
            serde_json::to_string_pretty(&features_json(store, project)?).unwrap_or_default(),
        ),
    ];
    let mut written = Vec::with_capacity(files.len());
    for (name, contents) in files {
        let path = directory.join(name);
        std::fs::write(&path, contents)?;
        written.push(path);
    }
    Ok(written)
}
