use std::path::Path;

use agent_runner_config::ProjectConfig;
use agent_runner_engine::workflows::Mode;
use serde_json::json;

use crate::app::App;
use crate::cli::{ModeArgs, WorkflowCommand};
use crate::commands::run::{RequestKind, single_request};
use crate::error::{CliError, CliResult};
use crate::output::table;

struct Entry {
    name: String,
    origin: &'static str,
    changes_code: bool,
    instructions: String,
}

fn entries(app: &mut App) -> CliResult<Vec<Entry>> {
    let mut list: Vec<Entry> = Mode::all()
        .iter()
        .map(|mode| Entry {
            name: mode.name().to_string(),
            origin: "built-in",
            changes_code: mode.changes_code(),
            instructions: mode.instructions(None),
        })
        .collect();
    if let Ok(project) = app.project() {
        let (config, _) = ProjectConfig::load(Path::new(&project.root_path))?;
        for workflow in config.workflow {
            list.retain(|entry| entry.name != workflow.name);
            list.push(Entry {
                name: workflow.name,
                origin: "project",
                changes_code: workflow.changes_code,
                instructions: workflow.instructions,
            });
        }
    }
    Ok(list)
}

pub fn run(app: &mut App, command: WorkflowCommand) -> CliResult {
    match command {
        WorkflowCommand::List => {
            let list = entries(app)?;
            let rows: Vec<serde_json::Value> = list
                .iter()
                .map(|e| json!({ "name": e.name, "origin": e.origin, "changes_code": e.changes_code }))
                .collect();
            app.out.emit(&rows, |style| {
                let rows: Vec<Vec<String>> = list
                    .iter()
                    .map(|e| {
                        vec![
                            e.name.clone(),
                            e.origin.to_string(),
                            if e.changes_code {
                                "changes code"
                            } else {
                                "read-only"
                            }
                            .to_string(),
                        ]
                    })
                    .collect();
                table(&["workflow", "source", "kind"], &rows, style)
            });
            Ok(())
        }
        WorkflowCommand::Show { name } => {
            let entry = entries(app)?
                .into_iter()
                .find(|e| e.name == name)
                .ok_or_else(|| {
                    CliError::not_found(format!("no workflow named '{name}'"))
                        .with_hint("list them with `agent-runner workflow list`")
                })?;
            app.out.emit(
                &json!({ "name": entry.name, "origin": entry.origin, "changes_code": entry.changes_code, "instructions": entry.instructions }),
                |style| {
                    format!(
                        "{} ({}, {})\n\n{}",
                        style.bold(&entry.name),
                        entry.origin,
                        if entry.changes_code { "changes code" } else { "read-only" },
                        entry.instructions
                    )
                },
            );
            Ok(())
        }
        WorkflowCommand::Run { name, args } => run_named(app, &name, args),
    }
}

fn run_named(app: &mut App, name: &str, args: ModeArgs) -> CliResult {
    if let Some(mode) = Mode::all().iter().find(|mode| mode.name() == name) {
        let project = app.project()?;
        let (config, _) = ProjectConfig::load(Path::new(&project.root_path))?;
        if !config.workflow.iter().any(|w| w.name == name) {
            return crate::commands::run::mode(app, *mode, args, None);
        }
    }
    let entry = entries(app)?
        .into_iter()
        .find(|e| e.name == name)
        .ok_or_else(|| {
            CliError::not_found(format!("no workflow named '{name}'"))
                .with_hint("list them with `agent-runner workflow list`, or add [[workflow]] entries to .agent-runner/project.toml")
        })?;
    single_request(
        app,
        RequestKind {
            name: entry.name,
            kind: agent_runner_core::TaskKind::Chore,
            changes_code: entry.changes_code,
            instructions: entry.instructions,
        },
        args,
    )
}
