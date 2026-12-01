use std::path::{Path, PathBuf};

use agent_runner_git::Git;
use serde_json::json;

use crate::app::App;
use crate::cli::RepoCommand;
use crate::error::{CliError, CliResult};
use crate::output::{relative_time, table};

fn repositories(app: &mut App) -> CliResult<Vec<(String, Git)>> {
    let project = app.project()?;
    let root = PathBuf::from(&project.root_path);
    let mut repositories = Vec::new();
    for component in app.store()?.list_components(project.id)? {
        if !matches!(
            component.kind,
            agent_runner_core::ComponentKind::Repository
                | agent_runner_core::ComponentKind::Worktree
        ) {
            continue;
        }
        let path = if Path::new(&component.path).is_absolute() {
            PathBuf::from(&component.path)
        } else {
            root.join(&component.path)
        };
        if let Some(git) = Git::try_open(&path) {
            let label = if component.path.is_empty() {
                ".".to_string()
            } else {
                component.path.clone()
            };
            repositories.push((label, git));
        }
    }
    if repositories.is_empty()
        && let Some(git) = Git::try_open(&root)
    {
        repositories.push((".".into(), git));
    }
    if repositories.is_empty() {
        return Err(CliError::not_found(format!(
            "{} has no git repositories",
            project.slug
        )));
    }
    Ok(repositories)
}

pub fn run(app: &mut App, command: RepoCommand) -> CliResult {
    let repositories = repositories(app)?;
    match command {
        RepoCommand::Status => {
            let mut entries = Vec::new();
            for (label, git) in &repositories {
                let status = git
                    .status()
                    .map_err(|error| CliError::failure(error.to_string()))?;
                entries.push(json!({ "repository": label, "status": status, "remote": git.remote_url("origin").map(|url| agent_runner_engine::github::sanitize_remote(&url)) }));
            }
            app.out.emit(&entries, |style| {
                let mut lines = Vec::new();
                for entry in &entries {
                    let status = &entry["status"];
                    let changes = status["changes"].as_array().cloned().unwrap_or_default();
                    let conflicts = changes
                        .iter()
                        .filter(|c| c["index"] == "U" || c["worktree"] == "U")
                        .count();
                    let mut line = format!(
                        "{} {} {}",
                        style.bold(entry["repository"].as_str().unwrap_or(".")),
                        status["branch"].as_str().unwrap_or("(detached)"),
                        style.dim(&format!("↑{} ↓{}", status["ahead"], status["behind"]))
                    );
                    line.push_str(&if changes.is_empty() {
                        format!(" · {}", style.green("clean"))
                    } else {
                        format!(" · {} changed", changes.len())
                    });
                    if conflicts > 0 {
                        line.push_str(&format!(
                            " · {}",
                            style.red(&format!("{conflicts} conflicted"))
                        ));
                    }
                    lines.push(line);
                    for change in changes.iter().take(15) {
                        lines.push(format!(
                            "    {}{} {}",
                            change["index"].as_str().unwrap_or(" "),
                            change["worktree"].as_str().unwrap_or(" "),
                            change["path"].as_str().unwrap_or("")
                        ));
                    }
                }
                lines.join("\n")
            });
        }
        RepoCommand::Log { limit } => {
            let (label, git) = &repositories[0];
            let commits = git
                .log(limit, None)
                .map_err(|error| CliError::failure(error.to_string()))?;
            app.out.emit(
                &json!({ "repository": label, "commits": commits }),
                |style| {
                    let rows: Vec<Vec<String>> = commits
                        .iter()
                        .map(|c| {
                            let when = chrono::DateTime::from_timestamp(c.timestamp, 0)
                                .map(relative_time)
                                .unwrap_or_default();
                            vec![
                                c.short_sha.clone(),
                                c.subject.clone(),
                                c.author.clone(),
                                when,
                            ]
                        })
                        .collect();
                    table(&["commit", "subject", "author", "when"], &rows, style)
                },
            );
        }
        RepoCommand::Branches => {
            let mut entries = Vec::new();
            for (label, git) in &repositories {
                let branches = git
                    .branches()
                    .map_err(|error| CliError::failure(error.to_string()))?;
                let worktrees = git.worktrees().unwrap_or_default();
                let tags = git.tags(10).unwrap_or_default();
                entries.push(json!({ "repository": label, "branches": branches, "worktrees": worktrees, "tags": tags }));
            }
            app.out.emit(&entries, |style| {
                let mut lines = Vec::new();
                for entry in &entries {
                    lines.push(style.bold(entry["repository"].as_str().unwrap_or(".")));
                    for branch in entry["branches"].as_array().cloned().unwrap_or_default() {
                        let marker = if branch["current"] == true { "*" } else { " " };
                        let upstream = branch["upstream"]
                            .as_str()
                            .map(|u| format!(" → {u}"))
                            .unwrap_or_default();
                        lines.push(format!(
                            "  {marker} {}{}",
                            branch["name"].as_str().unwrap_or(""),
                            style.dim(&upstream)
                        ));
                    }
                    let worktrees = entry["worktrees"].as_array().cloned().unwrap_or_default();
                    if worktrees.len() > 1 {
                        lines.push(style.dim("  worktrees:"));
                        for worktree in worktrees {
                            lines.push(format!(
                                "    {} {}",
                                worktree["path"].as_str().unwrap_or(""),
                                style.dim(worktree["branch"].as_str().unwrap_or(""))
                            ));
                        }
                    }
                    let tags: Vec<String> = entry["tags"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(|t| t.as_str().map(str::to_string))
                        .collect();
                    if !tags.is_empty() {
                        lines.push(format!("  {} {}", style.dim("tags:"), tags.join(", ")));
                    }
                }
                lines.join("\n")
            });
        }
    }
    Ok(())
}
