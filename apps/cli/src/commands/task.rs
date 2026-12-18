use agent_runner_core::{
    CompletionSource, Priority, Readiness, RunScope, Task, TaskKind, TaskStatus,
};
use agent_runner_engine::organizer::{self, TaskInput, TaskView};
use agent_runner_engine::verification::{self, VerificationContext};
use agent_runner_process::CancelFlag;
use agent_runner_store::{NewTask, TaskFilter, TaskPatch};
use serde_json::json;

use crate::app::App;
use crate::cli::{DependencyCommand, TaskCommand, TaskFields};
use crate::error::{CliError, CliResult};
use crate::output::{Style, relative_time, table};

fn parse_fields(fields: &TaskFields) -> CliResult<(Option<Priority>, Option<TaskKind>)> {
    let priority = fields
        .priority
        .as_deref()
        .map(str::parse::<Priority>)
        .transpose()?;
    let kind = fields
        .kind
        .as_deref()
        .map(str::parse::<TaskKind>)
        .transpose()?;
    Ok((priority, kind))
}

fn readiness_label(readiness: &Readiness, task: &Task) -> String {
    match readiness {
        Readiness::NotSchedulable { .. } => task.status.to_string(),
        other => other.label().to_string(),
    }
}

fn render_view(view: &TaskView, style: &Style) -> String {
    let task = &view.task;
    let mut lines = vec![format!(
        "{} {}",
        style.bold(&task.key),
        style.bold(&task.title)
    )];
    lines.push(format!(
        "{} · {} · {} · attempts {}/{}",
        style.status(&readiness_label(&view.readiness, task)),
        task.priority,
        task.kind,
        task.attempts,
        task.max_attempts
    ));
    if let Some(reason) = &task.blocked_reason {
        lines.push(format!("{} {reason}", style.yellow("reason:")));
    }
    if let Some(description) = &task.description {
        lines.push(String::new());
        lines.push(description.clone());
    }
    if !task.acceptance_criteria.is_empty() {
        lines.push(format!("\n{}", style.bold("Acceptance criteria")));
        for criterion in &task.acceptance_criteria {
            lines.push(format!("  - {criterion}"));
        }
    }
    let refs = |label: &str, items: &[organizer::TaskRef], lines: &mut Vec<String>| {
        if !items.is_empty() {
            lines.push(format!("\n{}", style.bold(label)));
            for item in items {
                lines.push(format!(
                    "  {} {} {}",
                    item.key,
                    item.title,
                    style.dim(&format!("[{}]", item.status))
                ));
            }
        }
    };
    refs("Depends on", &view.dependencies, &mut lines);
    refs("Required by", &view.dependents, &mut lines);
    if let Some(feature) = &view.feature {
        lines.push(format!(
            "\n{} {} {}",
            style.dim("feature"),
            feature.key,
            feature.title
        ));
    }
    if let Some(milestone) = &view.milestone {
        lines.push(format!(
            "{} {} {}",
            style.dim("milestone"),
            milestone.key,
            milestone.title
        ));
    }
    if !task.labels.is_empty() {
        lines.push(format!(
            "{} {}",
            style.dim("labels"),
            task.labels.join(", ")
        ));
    }
    if !task.source_refs.is_empty() {
        lines.push(format!(
            "{} {}",
            style.dim("sources"),
            task.source_refs.join(", ")
        ));
    }
    if !view.verifications.is_empty() {
        lines.push(format!("\n{}", style.bold("Verification")));
        for verification in view.verifications.iter().take(6) {
            let state = if verification.passed {
                style.green("passed")
            } else {
                style.red("failed")
            };
            lines.push(format!(
                "  #{:<4} {:<10} {state}  {}  {}",
                verification.id,
                verification.gate,
                style.dim(&verification.command),
                style.dim(&relative_time(verification.created_at))
            ));
        }
    }
    if !view.sessions.is_empty() {
        lines.push(format!("\n{}", style.bold("Sessions")));
        for session in &view.sessions {
            lines.push(format!(
                "  {} {:<8} {:<10} {}",
                &session.id[..8],
                session.provider,
                style.status(session.status.as_str()),
                style.dim(&relative_time(session.started_at))
            ));
        }
    }
    lines.push(format!("\n{}", style.bold("History")));
    for entry in view.history.iter().rev().take(8).rev() {
        let from = entry
            .from_status
            .map(|s| s.to_string())
            .unwrap_or_else(|| "—".into());
        let reason = entry.reason.clone().unwrap_or_default();
        lines.push(format!(
            "  {} {from} → {} {} {}",
            style.dim(&entry.created_at.format("%Y-%m-%d %H:%M").to_string()),
            entry.to_status,
            style.dim(&format!("({})", entry.actor)),
            reason
        ));
    }
    lines.join("\n")
}

fn transition(
    app: &mut App,
    key: &str,
    to: TaskStatus,
    reason: Option<&str>,
    completion: Option<CompletionSource>,
) -> CliResult<Task> {
    let project = app.project()?;
    let task = organizer::resolve_task(app.store()?, &project, key)?;
    Ok(app
        .store()?
        .transition_task(task.id, to, reason, "user", None, completion)?)
}

pub fn run(app: &mut App, command: TaskCommand) -> CliResult {
    match command {
        TaskCommand::Add {
            title,
            fields,
            depends_on,
        } => {
            let project = app.project()?;
            let (priority, kind) = parse_fields(&fields)?;
            let mut task = NewTask::titled(title);
            task.description = fields.description.clone();
            task.priority = priority.unwrap_or(Priority::Medium);
            task.kind = kind.unwrap_or(TaskKind::Task);
            task.labels = fields.labels.clone();
            task.acceptance_criteria = fields.acceptance.clone();
            if let Some(max) = fields.max_attempts {
                task.max_attempts = max;
            }
            let created = organizer::create_task(
                app.store()?,
                &project,
                TaskInput {
                    task: Some(task),
                    depends_on,
                    feature_key: fields.feature.clone(),
                    milestone_key: fields.milestone.clone(),
                },
            )?;
            app.out.emit(&created, |style| {
                format!(
                    "{} {} {}",
                    style.green("Created"),
                    style.bold(&created.key),
                    created.title
                )
            });
            Ok(())
        }
        TaskCommand::List {
            statuses,
            label,
            milestone,
            ready,
            all,
        } => {
            let project = app.project()?;
            let statuses = statuses
                .iter()
                .map(|s| s.parse::<TaskStatus>())
                .collect::<Result<Vec<_>, _>>()?;
            let milestone_id = match &milestone {
                Some(key) => Some(app.store()?.milestone_by_key(project.id, key)?.id),
                None => None,
            };
            let filter = TaskFilter {
                statuses: statuses.clone(),
                label,
                milestone_id,
                ..TaskFilter::default()
            };
            let tasks = app.store()?.list_tasks(project.id, &filter)?;
            let snapshot = organizer::ProjectSnapshot::load(app.store()?, project.id)?;
            let scheduler = snapshot.scheduler();
            let now = chrono::Utc::now();
            let visible: Vec<(Task, Readiness)> = tasks
                .into_iter()
                .filter(|task| {
                    all || !statuses.is_empty()
                        || !matches!(task.status, TaskStatus::Completed | TaskStatus::Cancelled)
                })
                .map(|task| {
                    let readiness = scheduler.readiness(&task, now);
                    (task, readiness)
                })
                .filter(|(_, readiness)| !ready || *readiness == Readiness::Ready)
                .collect();
            let json_rows: Vec<serde_json::Value> = visible
                .iter()
                .map(|(task, readiness)| json!({ "task": task, "readiness": readiness }))
                .collect();
            app.out.emit(&json_rows, |style| {
                if visible.is_empty() {
                    return "No matching tasks.".to_string();
                }
                let rows: Vec<Vec<String>> = visible
                    .iter()
                    .map(|(task, readiness)| {
                        vec![
                            task.key.clone(),
                            style.status(&readiness_label(readiness, task)),
                            task.priority.to_string(),
                            task.title.clone(),
                            task.labels.join(","),
                        ]
                    })
                    .collect();
                table(
                    &["key", "state", "priority", "title", "labels"],
                    &rows,
                    style,
                )
            });
            Ok(())
        }
        TaskCommand::Show { key } => {
            let project = app.project()?;
            let view = organizer::task_view(app.store()?, &project, &key)?;
            app.out.emit(&view, |style| render_view(&view, style));
            Ok(())
        }
        TaskCommand::Next { milestone, label } => {
            let project = app.project()?;
            let scope = RunScope {
                milestone_key: milestone,
                labels: label.into_iter().collect(),
                ..RunScope::default()
            };
            let next = organizer::next_task(app.store()?, &project, &scope)?;
            app.out.emit(&next, |style| match &next.task {
                Some(task) => {
                    let mut text = format!(
                        "{} {}\n{}",
                        style.bold(&task.key),
                        task.title,
                        style.dim(&next.reason)
                    );
                    if !task.acceptance_criteria.is_empty() {
                        text.push_str("\nAcceptance criteria:");
                        for criterion in &task.acceptance_criteria {
                            text.push_str(&format!("\n  - {criterion}"));
                        }
                    }
                    text
                }
                None => format!(
                    "{}\n{}",
                    next.reason,
                    style.dim(&format!(
                        "{} waiting · {} blocked",
                        next.waiting_count, next.blocked_count
                    ))
                ),
            });
            Ok(())
        }
        TaskCommand::Update { key, title, fields } => {
            let project = app.project()?;
            let task = organizer::resolve_task(app.store()?, &project, &key)?;
            let (priority, kind) = parse_fields(&fields)?;
            let feature_id = match &fields.feature {
                Some(key) => Some(Some(app.store()?.feature_by_key(project.id, key)?.id)),
                None => None,
            };
            let milestone_id = match &fields.milestone {
                Some(key) => Some(Some(app.store()?.milestone_by_key(project.id, key)?.id)),
                None => None,
            };
            let mut labels = task.labels.clone();
            labels.extend(
                fields
                    .labels
                    .iter()
                    .filter(|l| !task.labels.contains(l))
                    .cloned(),
            );
            let mut acceptance = task.acceptance_criteria.clone();
            acceptance.extend(fields.acceptance.iter().cloned());
            let patch = TaskPatch {
                title,
                description: fields.description.clone(),
                kind,
                priority,
                labels: (!fields.labels.is_empty()).then_some(labels),
                acceptance_criteria: (!fields.acceptance.is_empty()).then_some(acceptance),
                feature_id,
                milestone_id,
                max_attempts: fields.max_attempts,
            };
            let updated = app.store()?.update_task(task.id, &patch)?;
            app.out.emit(&updated, |style| {
                format!("{} {}", style.green("Updated"), updated.key)
            });
            Ok(())
        }
        TaskCommand::Dep { command } => {
            let project = app.project()?;
            let (task_key, depends_key, add) = match command {
                DependencyCommand::Add { task, depends_on } => (task, depends_on, true),
                DependencyCommand::Remove { task, depends_on } => (task, depends_on, false),
            };
            let task = organizer::resolve_task(app.store()?, &project, &task_key)?;
            let dependency = organizer::resolve_task(app.store()?, &project, &depends_key)?;
            if add {
                app.store()?.add_dependency(task.id, dependency.id)?;
            } else if !app.store()?.remove_dependency(task.id, dependency.id)? {
                return Err(CliError::not_found(format!(
                    "{} does not depend on {}",
                    task.key, dependency.key
                )));
            }
            let verb = if add {
                "now depends on"
            } else {
                "no longer depends on"
            };
            app.out.emit(
                &json!({ "task": task.key, "depends_on": dependency.key, "added": add }),
                |_| format!("{} {verb} {}", task.key, dependency.key),
            );
            Ok(())
        }
        TaskCommand::Start { key } => {
            let project = app.project()?;
            let task = organizer::resolve_task(app.store()?, &project, &key)?;
            let expiry = chrono::Utc::now() + chrono::Duration::days(7);
            if !app.store()?.acquire_lease(task.id, "user", expiry, None)? {
                return Err(CliError::invalid(format!(
                    "{} cannot be started while it is {} or leased by another run",
                    task.key, task.status
                )));
            }
            let task = app.store()?.task(task.id)?;
            app.out.emit(&task, |style| {
                format!("{} {} {}", style.yellow("Started"), task.key, task.title)
            });
            Ok(())
        }
        TaskCommand::Done { key, verify, note } => {
            let project = app.project()?;
            let task = organizer::resolve_task(app.store()?, &project, &key)?;
            if !verify {
                let done = app.store()?.transition_task(
                    task.id,
                    TaskStatus::Completed,
                    note.as_deref().or(Some("completed manually")),
                    "user",
                    None,
                    Some(CompletionSource::Manual),
                )?;
                app.out.emit(&done, |style| {
                    format!(
                        "{} {} {}",
                        style.green("Completed"),
                        done.key,
                        style.dim("(manual, no verification evidence)")
                    )
                });
                return Ok(());
            }
            let commands = {
                let paths = app.paths.clone();
                verification::trusted_commands(app.store()?, &paths, &project)?
            };
            if !commands.iter().any(|gate| gate.required) {
                return Err(CliError::invalid("this project has no required verification gates")
                    .with_hint("add [[verify]] entries with `agent-runner project config --edit`, or complete without --verify"));
            }
            let out = app.out;
            let report = verification::run_gates(
                app.store()?,
                &project,
                &commands,
                &VerificationContext {
                    task_id: Some(task.id),
                    run_id: None,
                    session_id: None,
                    workdir: None,
                },
                &CancelFlag::new(),
                |gate| {
                    let state = if gate.passed { "passed" } else { "failed" };
                    out.progress(&format!("{} {state} ({} ms)", gate.name, gate.duration_ms));
                },
            )?;
            if !report.passed {
                return Err(CliError::failure(format!(
                    "verification failed: {}",
                    report.summary()
                ))
                .with_hint(format!(
                    "inspect the output with `agent-runner task show {}`",
                    task.key
                )));
            }
            let done = app.store()?.transition_task(
                task.id,
                TaskStatus::Completed,
                Some(&report.summary()),
                "user",
                None,
                Some(CompletionSource::Verified),
            )?;
            app.out
                .emit(&json!({ "task": done, "verification": report }), |style| {
                    format!(
                        "{} {} {}",
                        style.green("Completed"),
                        done.key,
                        style.dim(&format!("(verified: {})", report.summary()))
                    )
                });
            Ok(())
        }
        TaskCommand::Block { key, reason } => {
            let task = transition(app, &key, TaskStatus::Blocked, Some(&reason), None)?;
            app.out.emit(&task, |style| {
                format!("{} {} — {reason}", style.red("Blocked"), task.key)
            });
            Ok(())
        }
        TaskCommand::Reopen { key } => {
            let task = transition(app, &key, TaskStatus::Pending, Some("reopened"), None)?;
            app.out.emit(&task, |_| format!("Reopened {}", task.key));
            Ok(())
        }
        TaskCommand::Cancel { key } => {
            let task = transition(
                app,
                &key,
                TaskStatus::Cancelled,
                Some("cancelled by user"),
                None,
            )?;
            app.out.emit(&task, |_| format!("Cancelled {}", task.key));
            Ok(())
        }
        TaskCommand::Graph => {
            let project = app.project()?;
            let graph = organizer::graph_view(app.store()?, &project)?;
            app.out.emit(&graph, |style| {
                if graph.order.is_empty() {
                    return "No tasks.".to_string();
                }
                let mut lines = vec![style.bold("Dependency order")];
                for (index, task) in graph.order.iter().enumerate() {
                    let critical = if graph.critical_path.contains(&task.key) {
                        style.yellow("●")
                    } else {
                        " ".to_string()
                    };
                    lines.push(format!(
                        "{:>4}. {critical} {} {} {}",
                        index + 1,
                        task.key,
                        task.title,
                        style.dim(&format!("[{}]", task.status))
                    ));
                }
                lines.push(format!(
                    "\n{} {}",
                    style.dim("critical path:"),
                    graph.critical_path.join(" → ")
                ));
                lines.join("\n")
            });
            Ok(())
        }
    }
}
