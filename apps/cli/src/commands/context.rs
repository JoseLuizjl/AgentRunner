use agent_runner_config::ContextLevel;
use agent_runner_engine::{context, knowledge, organizer};
use serde_json::json;

use crate::app::App;
use crate::cli::ContextCommand;
use crate::error::{CliError, CliResult};

pub fn run(app: &mut App, command: ContextCommand) -> CliResult {
    let project = app.project()?;
    match command {
        ContextCommand::Show {
            task,
            budget,
            level,
        } => {
            let task = match task {
                Some(key) => organizer::resolve_task(app.store()?, &project, &key)?,
                None => organizer::next_task(app.store()?, &project, &Default::default())?
                    .task
                    .ok_or_else(|| CliError::not_found("no actionable task; pass a task key"))?,
            };
            let level = match level.as_deref() {
                Some("minimal") => ContextLevel::Minimal,
                Some(_) => ContextLevel::Standard,
                None => app
                    .project_config(&project)?
                    .config
                    .execution
                    .context
                    .unwrap_or(app.config.runs.context),
            };
            let packet = context::build_packet(app.store()?, &project, &task, budget, level)?;
            app.out
                .emit(&json!({ "task": task.key, "packet": packet }), |style| {
                    let mut text = format!(
                        "{} for {} · {} of {} tokens\n",
                        style.bold("Context packet"),
                        task.key,
                        packet.total_tokens,
                        packet.budget_tokens
                    );
                    for section in &packet.sections {
                        let sources = if section.sources.is_empty() {
                            String::new()
                        } else {
                            format!(" ← {}", section.sources.join(", "))
                        };
                        text.push_str(&format!(
                            "{}\n",
                            style.dim(&format!(
                                "  {} ({} tokens){sources}",
                                section.title, section.tokens
                            ))
                        ));
                    }
                    if !packet.omitted.is_empty() {
                        text.push_str(&format!(
                            "{}\n",
                            style.yellow(&format!(
                                "  omitted to fit the budget: {}",
                                packet.omitted.join(", ")
                            ))
                        ));
                    }
                    text.push('\n');
                    text.push_str(&packet.render());
                    text
                });
        }
        ContextCommand::Search { query, limit } => {
            let embedder =
                agent_runner_engine::semantic::Embedder::from_config(&app.config.memory)?;
            let result =
                knowledge::search_with(app.store()?, &project, &query, limit, embedder.as_ref())?;
            if let Some(note) = &result.note {
                app.out.progress(note);
            }
            let hits = result.hits;
            app.out.emit(&hits, |style| {
                if hits.is_empty() {
                    return "Nothing matched.".to_string();
                }
                hits.iter()
                    .map(|hit| {
                        format!(
                            "{:<28} {:<22} {}\n{}",
                            hit.reference,
                            style.dim(&hit.kind),
                            style.bold(&hit.title),
                            style.dim(&format!("  {}", hit.snippet))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        ContextCommand::Get { reference } => {
            let item = knowledge::expand(app.store()?, &project, &reference)?;
            app.out.emit(&item, |style| {
                let note = if item.truncated { " (truncated)" } else { "" };
                format!(
                    "{} {}\n\n{}",
                    style.bold(&item.title),
                    style.dim(&format!("~{} tokens{note}", item.tokens)),
                    item.body
                )
            });
        }
        ContextCommand::Handoff => {
            let text = knowledge::handoff(app.store()?, &project)?;
            app.out.emit(&json!({ "handoff": text }), |_| text.clone());
        }
    }
    Ok(())
}
