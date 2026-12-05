use std::collections::BTreeMap;
use std::path::Path;

use agent_runner_config::{ConfigSource, ProjectConfig};
use agent_runner_core::{
    Component, Document, DocumentKind, Feature, OperatingMode, OrganizationLevel, Project,
    ProjectProfile, ProjectState, Task, TaskStatus,
};
use agent_runner_engine::registry;
use agent_runner_store::TaskFilter;
use serde::Serialize;
use serde_json::json;

use crate::app::App;
use crate::cli::ProjectCommand;
use crate::error::{CliError, CliResult, ErrorKind};
use crate::output::{Style, relative_time, table};

#[derive(Serialize)]
struct ProjectDetails {
    project: Project,
    components: Vec<Component>,
    documents: Vec<Document>,
    task_counts: BTreeMap<String, usize>,
    features: Vec<Feature>,
    next_tasks: Vec<Task>,
    config_present: bool,
    config_trusted: bool,
}

fn details(app: &mut App, project: Project) -> CliResult<ProjectDetails> {
    let store = app.store()?;
    let components = store.list_components(project.id)?;
    let documents = store.list_documents(project.id, None)?;
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let graph = store.task_graph(project.id)?;
    let scheduler = agent_runner_core::Scheduler::new(&tasks, &graph);
    let next_tasks: Vec<Task> = scheduler
        .ready_tasks(chrono::Utc::now())
        .into_iter()
        .take(5)
        .cloned()
        .collect();
    let mut task_counts = BTreeMap::new();
    for task in &tasks {
        *task_counts.entry(task.status.to_string()).or_insert(0) += 1;
    }
    let features = store.list_features(project.id)?;
    let approved = store.trusted_config_hash(project.id)?;
    let loaded = app.project_config(&project)?;
    Ok(ProjectDetails {
        config_present: loaded.source != ConfigSource::Default,
        config_trusted: loaded.trusted(approved.as_deref()),
        project,
        components,
        documents,
        task_counts,
        features,
        next_tasks,
    })
}

fn render_details(details: &ProjectDetails, style: &Style, markdown: bool) -> String {
    let project = &details.project;
    let heading = |text: &str| {
        if markdown {
            format!("\n## {text}\n")
        } else {
            format!("\n{}", style.bold(text))
        }
    };
    let mut lines = Vec::new();
    if markdown {
        lines.push(format!("# {}", project.name));
    } else {
        lines.push(format!(
            "{} {}",
            style.bold(&project.name),
            style.dim(&format!("({} · {})", project.slug, project.key))
        ));
    }
    if let Some(description) = &project.description {
        lines.push(String::new());
        lines.push(description.clone());
    }
    lines.push(String::new());
    let field = |name: &str, value: String| {
        if markdown {
            format!("- **{name}:** {value}")
        } else {
            format!("{:<10} {value}", style.dim(name))
        }
    };
    lines.push(field("path", project.root_path.clone()));
    lines.push(field("state", style.status(project.state.as_str())));
    lines.push(field("mode", project.mode.to_string()));
    lines.push(field("level", project.org_level.to_string()));
    if !project.stack.is_empty() {
        lines.push(field("stack", project.stack.join(", ")));
    }
    if !project.profiles.is_empty() {
        lines.push(field(
            "profiles",
            project
                .profiles
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        ));
    }
    let config = match (details.config_present, details.config_trusted) {
        (false, _) => "none (run `agent-runner init`)".to_string(),
        (true, true) => "trusted".to_string(),
        (true, false) => style.yellow("present, not trusted (run `agent-runner project trust`)"),
    };
    lines.push(field("config", config));
    let total: usize = details.task_counts.values().sum();
    if total > 0 {
        lines.push(heading("Tasks"));
        let summary = details
            .task_counts
            .iter()
            .map(|(status, count)| format!("{count} {}", style.status(status)))
            .collect::<Vec<_>>()
            .join(" · ");
        lines.push(summary);
        if !details.next_tasks.is_empty() {
            lines.push(String::new());
            lines.push(if markdown {
                "Next actionable:".to_string()
            } else {
                style.dim("next actionable")
            });
            for task in &details.next_tasks {
                lines.push(format!(
                    "  {} {} {}",
                    task.key,
                    task.title,
                    style.dim(&format!("[{}]", task.priority))
                ));
            }
        }
    }
    if !details.features.is_empty() {
        lines.push(heading("Features"));
        for feature in &details.features {
            lines.push(format!(
                "  {:<10} {:<24} {}",
                feature.key,
                style.status(feature.maturity.as_str()),
                feature.title
            ));
        }
    }
    if !details.components.is_empty() {
        lines.push(heading("Components"));
        for component in &details.components {
            let path = if component.path.is_empty() {
                ".".to_string()
            } else {
                component.path.clone()
            };
            let remote = component.vcs_remote.clone().unwrap_or_default();
            lines.push(format!(
                "  {:<12} {:<28} {}",
                component.kind.to_string(),
                path,
                style.dim(&remote)
            ));
        }
    }
    let instructions: Vec<&Document> = details
        .documents
        .iter()
        .filter(|d| d.kind == DocumentKind::Instructions)
        .collect();
    if !instructions.is_empty() {
        lines.push(heading("Agent instructions"));
        for document in instructions {
            lines.push(format!("  {}", document.path));
        }
    }
    let other_docs = details
        .documents
        .iter()
        .filter(|d| d.kind != DocumentKind::Instructions)
        .count();
    if other_docs > 0 {
        let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
        for document in details
            .documents
            .iter()
            .filter(|d| d.kind != DocumentKind::Instructions)
        {
            *by_kind.entry(document.kind.to_string()).or_insert(0) += 1;
        }
        lines.push(heading("Documentation"));
        lines.push(format!(
            "  {}",
            by_kind
                .iter()
                .map(|(kind, count)| format!("{count} {kind}"))
                .collect::<Vec<_>>()
                .join(" · ")
        ));
    }
    lines.join("\n")
}

pub fn run(app: &mut App, command: ProjectCommand) -> CliResult {
    match command {
        ProjectCommand::Add { path, name } => {
            let path = App::require_dir(&path)?;
            let outcome = registry::register_project(app.store()?, &path, None, name.as_deref())?;
            app.out.emit(&outcome, |style| {
                let verb = if outcome.created {
                    "Registered"
                } else {
                    "Refreshed"
                };
                let project = &outcome.project;
                let mut text = format!(
                    "{} {} {}\n{}",
                    style.green(verb),
                    style.bold(&project.name),
                    style.dim(&format!(
                        "({} · tasks use the {}- prefix)",
                        project.slug, project.key
                    )),
                    style.dim(&format!(
                        "{} components · {} documents indexed",
                        outcome.index.components,
                        outcome.index.documents_indexed + outcome.index.documents_unchanged
                    ))
                );
                if !project.stack.is_empty() {
                    text.push_str(&format!(
                        "\n{}",
                        style.dim(&format!("stack: {}", project.stack.join(", ")))
                    ));
                }
                text
            });
            Ok(())
        }
        ProjectCommand::List { all } => {
            registry::reconcile_missing(app.store()?)?;
            let projects: Vec<Project> = app
                .store()?
                .list_projects()?
                .into_iter()
                .filter(|project| all || project.state != ProjectState::Archived)
                .collect();
            let mut rows = Vec::new();
            let mut summaries = Vec::new();
            for project in &projects {
                let tasks = app
                    .store()?
                    .list_tasks(project.id, &TaskFilter::default())?;
                let open = tasks
                    .iter()
                    .filter(|task| !task.status.is_terminal())
                    .count();
                let done = tasks
                    .iter()
                    .filter(|task| task.status == TaskStatus::Completed)
                    .count();
                summaries.push(
                    json!({ "project": project, "open_tasks": open, "completed_tasks": done }),
                );
                rows.push(vec![
                    project.slug.clone(),
                    project.key.clone(),
                    project
                        .stack
                        .iter()
                        .take(3)
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", "),
                    format!("{open} open / {done} done"),
                    project.state.to_string(),
                    project.updated_at.to_rfc3339(),
                ]);
            }
            app.out.emit(&summaries, |style| {
                if rows.is_empty() {
                    return "No projects registered. Add one with `agent-runner project add <path>` or `agent-runner workspace add <path>`.".to_string();
                }
                let rows: Vec<Vec<String>> = rows
                    .iter()
                    .zip(&projects)
                    .map(|(row, project)| {
                        let mut row = row.clone();
                        row[4] = style.status(&row[4]);
                        row[5] = relative_time(project.updated_at);
                        row
                    })
                    .collect();
                table(&["project", "key", "stack", "tasks", "state", "updated"], &rows, style)
            });
            Ok(())
        }
        ProjectCommand::Inspect { project, markdown } => {
            let project = match project {
                Some(reference) => app.resolve_project(&reference)?,
                None => app.project()?,
            };
            let details = details(app, project)?;
            if markdown {
                println!("{}", render_details(&details, &app.out.style(), true));
                return Ok(());
            }
            app.out
                .emit(&details, |style| render_details(&details, style, false));
            Ok(())
        }
        ProjectCommand::Refresh { project } => {
            let project = match project {
                Some(reference) => app.resolve_project(&reference)?,
                None => app.project()?,
            };
            let report = registry::refresh_project(app.store()?, &project)?;
            app.out.emit(&report, |style| {
                format!(
                    "{} {} · {} components · {} documents changed · {} unchanged · {} removed",
                    style.green("Refreshed"),
                    project.slug,
                    report.components,
                    report.documents_indexed,
                    report.documents_unchanged,
                    report.documents_removed
                )
            });
            Ok(())
        }
        ProjectCommand::Move { project, new_path } => {
            let project = app.store()?.find_project(&project)?;
            let path = App::require_dir(&new_path)?;
            let text = path.to_string_lossy().to_string();
            app.store()?.relocate_project(project.id, &text)?;
            let project = app.store()?.project(project.id)?;
            registry::refresh_project(app.store()?, &project)?;
            app.out.emit(&project, |style| {
                format!("{} {} to {}", style.green("Moved"), project.slug, text)
            });
            Ok(())
        }
        ProjectCommand::Set {
            name,
            description,
            mode,
            level,
            profiles,
        } => {
            let project = app.project()?;
            let mode = mode
                .map(|value| value.parse::<OperatingMode>())
                .transpose()?;
            let level = level
                .map(|value| value.parse::<OrganizationLevel>())
                .transpose()?;
            let profiles = profiles
                .iter()
                .map(|value| value.parse::<ProjectProfile>())
                .collect::<Result<Vec<_>, _>>()?;
            if name.is_none()
                && description.is_none()
                && mode.is_none()
                && level.is_none()
                && profiles.is_empty()
            {
                return Err(CliError::invalid("nothing to change")
                    .with_hint("pass --name, --description, --mode, --level or --profile"));
            }
            let updated = app.store()?.update_project_settings(
                project.id,
                name.as_deref(),
                description.as_deref(),
                mode,
                level,
                (!profiles.is_empty()).then_some(profiles.as_slice()),
            )?;
            app.out.emit(&updated, |style| {
                format!("{} {}", style.green("Updated"), updated.slug)
            });
            Ok(())
        }
        ProjectCommand::Config { edit, move_out } => {
            let project = app.project()?;
            let loaded = app.project_config(&project)?;
            if move_out {
                if loaded.source != ConfigSource::Repository {
                    return Err(CliError::invalid(format!(
                        "{} is already outside the repository",
                        loaded.path.display()
                    )));
                }
                // Outside the repository the commands run without approval, so only content
                // the user already approved may move there.
                let approved = app.store()?.trusted_config_hash(project.id)?;
                if !loaded.trusted(approved.as_deref()) {
                    return Err(CliError::invalid(format!(
                        "{} has not been approved",
                        loaded.path.display()
                    ))
                    .with_hint(
                        "review it with `agent-runner project trust`, approve it with `--yes`, then move it",
                    ));
                }
                let moved = ProjectConfig::move_out_of_repository(
                    &app.paths,
                    &project.slug,
                    Path::new(&project.root_path),
                )?;
                app.out
                    .emit(&json!({ "from": loaded.path, "path": moved }), |style| {
                        format!(
                            "{} {} to {}",
                            style.green("Moved"),
                            loaded.path.display(),
                            moved.display()
                        )
                    });
                return Ok(());
            }
            if edit {
                if loaded.source == ConfigSource::Default {
                    loaded.config.save_to(&loaded.path)?;
                }
                open_in_editor(&loaded.path)?;
                return Ok(());
            }
            let text = std::fs::read_to_string(&loaded.path).unwrap_or_default();
            app.out.emit(
                &json!({ "path": loaded.path, "source": loaded.source, "config": loaded.config }),
                |style| {
                    let location = match loaded.source {
                        ConfigSource::Repository => {
                            "in the repository (commands need `agent-runner project trust`)"
                        }
                        ConfigSource::External => "in Agent Runner's config directory",
                        ConfigSource::Default => "not created yet; defaults apply",
                    };
                    format!(
                        "{} {}\n{}\n{}",
                        style.bold(&loaded.path.display().to_string()),
                        style.dim(&format!("({location})")),
                        if text.is_empty() {
                            style.dim("(empty)")
                        } else {
                            text.trim_end().to_string()
                        },
                        style.dim("Edit it with `agent-runner project config --edit`.")
                    )
                },
            );
            Ok(())
        }
        ProjectCommand::Trust { yes, revoke } => {
            let project = app.project()?;
            if revoke {
                app.store()?.set_trusted_config_hash(project.id, None)?;
                app.out.emit(&json!({ "trusted": false }), |_| {
                    "Revoked trust for this project's configuration.".into()
                });
                return Ok(());
            }
            let loaded = app.project_config(&project)?;
            if loaded.source != ConfigSource::Repository {
                app.out.emit(&json!({ "trusted": true, "changed": false, "source": loaded.source }), |_| {
                    format!(
                        "{} is stored outside the repository, so its commands need no approval.",
                        loaded.path.display()
                    )
                });
                return Ok(());
            }
            let config = loaded.config;
            let Some(hash) = loaded.hash else {
                return Err(CliError::not_found(
                    "this project has no configuration file",
                ));
            };
            let previous = app.store()?.trusted_config_hash(project.id)?;
            if previous.as_deref() == Some(hash.as_str()) {
                app.out
                    .emit(&json!({ "trusted": true, "changed": false }), |_| {
                        "Configuration is already trusted.".into()
                    });
                return Ok(());
            }
            let list_commands = |style: &crate::output::Style| {
                if config.verify.is_empty() {
                    return format!(
                        "
  {}",
                        style.dim("(no verification commands)")
                    );
                }
                config
                    .verify
                    .iter()
                    .map(|command| {
                        format!(
                            "
  {:<12} {}",
                            command.name, command.run
                        )
                    })
                    .collect::<String>()
            };
            if !yes {
                app.out.emit(
                    &json!({ "trusted": false, "preview": true, "hash": hash, "verify": config.verify }),
                    |style| {
                        format!(
                            "{} would be allowed to run these commands during verification and autonomous runs:{}

Review {} and run `agent-runner project trust --yes` to approve this exact content.",
                            project.slug,
                            list_commands(style),
                            loaded.path.display()
                        )
                    },
                );
                return Ok(());
            }
            app.store()?
                .set_trusted_config_hash(project.id, Some(&hash))?;
            app.out.emit(
                &json!({ "trusted": true, "verify": config.verify }),
                |style| {
                    format!(
                        "{} the configuration of {}. These verification commands may now run:{}",
                        style.green("Trusted"),
                        project.slug,
                        list_commands(style)
                    )
                },
            );
            Ok(())
        }
        ProjectCommand::Archive { project } => {
            let project = app.store()?.find_project(&project)?;
            let archived = registry::archive_project(app.store()?, &project)?;
            app.out.emit(&archived, |style| {
                format!(
                    "{} {}. Its tasks and history are kept; `agent-runner project restore {}` brings it back.",
                    style.green("Archived"),
                    archived.slug,
                    archived.slug
                )
            });
            Ok(())
        }
        ProjectCommand::Restore { project } => {
            let project = app.store()?.find_project(&project)?;
            let restored = registry::restore_project(app.store()?, &project)?;
            app.out.emit(&restored, |style| {
                format!("{} {}", style.green("Restored"), restored.slug)
            });
            Ok(())
        }
        ProjectCommand::Remove { project, yes } => {
            let project = app.store()?.find_project(&project)?;
            if !yes {
                return Err(CliError::new(
                    ErrorKind::PermissionRequired,
                    format!("removing '{}' deletes its tasks, features, memory and session history from Agent Runner", project.slug),
                )
                .with_hint(format!("re-run with --yes to confirm, or export first with `agent-runner export --project {}`", project.slug)));
            }
            registry::remove_project(app.store()?, &project)?;
            app.out.emit(&json!({ "removed": project.slug }), |_| {
                format!(
                    "Removed {}. Files in {} were not touched.",
                    project.slug, project.root_path
                )
            });
            Ok(())
        }
    }
}

fn open_in_editor(path: &Path) -> CliResult {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "notepad".into()
            } else {
                "vi".into()
            }
        });
    let mut parts = editor.split_whitespace();
    let program = parts.next().unwrap_or("vi");
    let status = std::process::Command::new(program)
        .args(parts)
        .arg(path)
        .status()
        .map_err(|error| CliError::failure(format!("could not start {program}: {error}")))?;
    if !status.success() {
        return Err(CliError::failure(format!("{program} exited with {status}")));
    }
    Ok(())
}
