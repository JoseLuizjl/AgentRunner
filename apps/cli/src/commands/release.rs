use std::path::{Path, PathBuf};

use agent_runner_core::{TaskKind, TaskStatus};
use agent_runner_git::Git;
use agent_runner_store::TaskFilter;
use chrono::{DateTime, Utc};
use serde_json::json;

use crate::app::App;
use crate::error::{CliError, CliResult, ErrorKind};

fn section(title: &str, items: &[String]) -> String {
    if items.is_empty() {
        return String::new();
    }
    let mut text = format!("\n### {title}\n\n");
    for item in items {
        text.push_str(&format!("- {item}\n"));
    }
    text
}

pub fn run(
    app: &mut App,
    since: Option<String>,
    version: Option<String>,
    output: Option<PathBuf>,
    tag: bool,
    yes: bool,
) -> CliResult {
    let project = app.project()?;
    let git = Git::open(Path::new(&project.root_path)).map_err(|error| {
        CliError::invalid(format!("release notes need a git repository: {error}"))
    })?;
    let since = since.or_else(|| git.tags(1).ok().and_then(|tags| tags.into_iter().next()));
    let cutoff: Option<DateTime<Utc>> = match &since {
        Some(reference) => {
            let commit = git
                .log(1, Some(reference))
                .map_err(|error| CliError::not_found(format!("{reference}: {error}")))?
                .into_iter()
                .next()
                .ok_or_else(|| CliError::not_found(format!("{reference} has no commits")))?;
            DateTime::from_timestamp(commit.timestamp, 0)
        }
        None => None,
    };
    let range = since.as_ref().map(|reference| format!("{reference}..HEAD"));
    let commits = git
        .log(1_000, range.as_deref())
        .map_err(|error| CliError::failure(error.to_string()))?;
    let tasks = app
        .store()?
        .list_tasks(project.id, &TaskFilter::default())?;
    let completed: Vec<_> = tasks
        .iter()
        .filter(|t| t.status == TaskStatus::Completed)
        .filter(|t| match (cutoff, t.completed_at) {
            (Some(cutoff), Some(at)) => at > cutoff,
            (Some(_), None) => false,
            (None, _) => true,
        })
        .collect();
    let open = tasks.iter().filter(|t| !t.status.is_terminal()).count();

    let mut added = Vec::new();
    let mut fixed = Vec::new();
    let mut changed = Vec::new();
    for task in &completed {
        let line = format!("{} ({})", task.title, task.key);
        match task.kind {
            TaskKind::Feature | TaskKind::Design => added.push(line),
            TaskKind::Bug => fixed.push(line),
            _ => changed.push(line),
        }
    }
    let mut other_commits = Vec::new();
    for commit in &commits {
        let subject = commit.subject.trim();
        if subject.starts_with("Merge ") || subject.starts_with("wip(") {
            continue;
        }
        let tracked = completed
            .iter()
            .any(|task| subject.to_lowercase().contains(&task.title.to_lowercase()));
        if !tracked {
            other_commits.push(format!("{subject} ({})", commit.short_sha));
        }
    }
    let title = version.clone().unwrap_or_else(|| "Unreleased".into());
    let mut notes = format!("## {title}\n");
    notes.push_str(&section("Added", &added));
    notes.push_str(&section("Fixed", &fixed));
    notes.push_str(&section("Changed", &changed));
    notes.push_str(&section("Other commits", &other_commits));
    if added.is_empty() && fixed.is_empty() && changed.is_empty() && other_commits.is_empty() {
        notes.push_str("\nNo changes since the last release.\n");
    }

    if let Some(path) = &output {
        std::fs::write(path, &notes)?;
    }
    let dirty = git.status().map(|s| s.is_dirty()).unwrap_or(false);
    let tag_name = version.as_ref().map(|v| {
        if v.starts_with('v') {
            v.clone()
        } else {
            format!("v{v}")
        }
    });
    let mut tagged = None;
    if tag {
        let name = tag_name
            .clone()
            .ok_or_else(|| CliError::invalid("--tag needs a VERSION"))?;
        if !yes {
            app.out.progress(&format!(
                "Would create the local annotated tag {name} at HEAD; add --yes to create it. Tags are never pushed."
            ));
        } else {
            if dirty {
                return Err(CliError::new(
                    ErrorKind::PermissionRequired,
                    "the working tree has uncommitted changes; commit or stash them before tagging",
                ));
            }
            git.create_tag(&name, &notes)
                .map_err(|error| CliError::failure(error.to_string()))?;
            tagged = Some(name);
        }
    }
    app.out.emit(
        &json!({
            "since": since,
            "version": version,
            "completed_tasks": completed.iter().map(|t| &t.key).collect::<Vec<_>>(),
            "commits": commits.len(),
            "open_tasks": open,
            "dirty": dirty,
            "notes": notes,
            "output": output,
            "tag": tagged,
        }),
        |style| {
            let mut text = notes.clone();
            text.push_str(&format!(
                "\n{}",
                style.dim(&format!(
                    "{} completed task(s) and {} commit(s) since {}; {open} task(s) still open{}",
                    completed.len(),
                    commits.len(),
                    since.as_deref().unwrap_or("the first commit"),
                    if dirty {
                        "; the working tree has uncommitted changes"
                    } else {
                        ""
                    }
                ))
            ));
            if let Some(path) = &output {
                text.push_str(&format!("\nWrote {}", path.display()));
            }
            if let Some(name) = &tagged {
                text.push_str(&format!(
                    "\n{} {name} (local only; push it yourself when ready)",
                    style.green("Tagged")
                ));
            }
            text
        },
    );
    Ok(())
}
