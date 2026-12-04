use agent_runner_core::TaskStatus;
use agent_runner_store::{NewMilestone, TaskFilter};
use serde_json::json;

use crate::app::App;
use crate::cli::MilestoneCommand;
use crate::error::{CliError, CliResult};
use crate::output::table;

pub fn run(app: &mut App, command: MilestoneCommand) -> CliResult {
    let project = app.project()?;
    match command {
        MilestoneCommand::Add {
            title,
            description,
            key,
        } => {
            let milestone = app.store()?.create_milestone(
                project.id,
                &NewMilestone {
                    title,
                    description,
                    key,
                    source_ref: None,
                },
            )?;
            app.out.emit(&milestone, |style| {
                format!(
                    "{} {} {}",
                    style.green("Added milestone"),
                    milestone.key,
                    milestone.title
                )
            });
        }
        MilestoneCommand::Edit {
            key,
            title,
            description,
        } => {
            if title.is_none() && description.is_none() {
                return Err(CliError::invalid("nothing to change")
                    .with_hint("pass --title or --description"));
            }
            let milestone = app.store()?.milestone_by_key(project.id, &key)?;
            let milestone = app.store()?.update_milestone(
                milestone.id,
                title.as_deref(),
                description.as_deref(),
            )?;
            app.out.emit(&milestone, |style| {
                format!(
                    "{} {} {}",
                    style.green("Updated milestone"),
                    milestone.key,
                    milestone.title
                )
            });
        }
        MilestoneCommand::List => {
            let milestones = app.store()?.list_milestones(project.id)?;
            let tasks = app
                .store()?
                .list_tasks(project.id, &TaskFilter::default())?;
            let summary: Vec<serde_json::Value> = milestones
                .iter()
                .map(|milestone| {
                    let linked: Vec<_> = tasks
                        .iter()
                        .filter(|t| t.milestone_id == Some(milestone.id))
                        .collect();
                    let done = linked
                        .iter()
                        .filter(|t| t.status == TaskStatus::Completed)
                        .count();
                    json!({ "milestone": milestone, "tasks": linked.len(), "completed": done })
                })
                .collect();
            app.out.emit(&summary, |style| {
                if milestones.is_empty() {
                    return "No milestones. Add one with `agent-runner milestone add <title>`."
                        .to_string();
                }
                let rows: Vec<Vec<String>> = summary
                    .iter()
                    .map(|entry| {
                        vec![
                            entry["milestone"]["key"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                            entry["milestone"]["title"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                            format!("{}/{}", entry["completed"], entry["tasks"]),
                        ]
                    })
                    .collect();
                table(&["key", "title", "done"], &rows, style)
            });
        }
    }
    Ok(())
}
