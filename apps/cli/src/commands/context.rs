use agent_runner_config::ContextLevel;
use agent_runner_core::Project;
use agent_runner_engine::instructions::{self, ProviderInstructions};
use agent_runner_engine::{context, knowledge, organizer};
use agent_runner_providers::instructions::{
    InstructionSettings, Loading, global_instruction_files,
};
use serde_json::json;

use crate::app::App;
use crate::cli::ContextCommand;
use crate::error::{CliError, CliResult};

fn context_level(app: &App, project: &Project) -> CliResult<ContextLevel> {
    Ok(app
        .project_config(project)?
        .config
        .execution
        .context
        .unwrap_or(app.config.runs.context))
}

fn loading_label(loading: Loading) -> &'static str {
    match loading {
        Loading::AtStart => "at start",
        Loading::InDirectory => "in its directory",
        Loading::NotLoaded => "not read",
        Loading::Undocumented => "undocumented",
    }
}

pub fn run(app: &mut App, command: ContextCommand) -> CliResult {
    let project = app.project()?;
    match command {
        ContextCommand::Instructions { provider } => {
            let provider = provider
                .or_else(|| app.config.default_provider.clone())
                .ok_or_else(|| {
                    CliError::invalid(
                        "pass --provider or set default_provider in the configuration",
                    )
                })?;
            let provider =
                agent_runner_providers::adapter_id(&provider, &app.config).unwrap_or(provider);
            let settings = InstructionSettings::from_environment();
            let level = context_level(app, &project)?;
            let report = instructions::instruction_report(
                app.store()?,
                &project,
                ProviderInstructions {
                    provider: &provider,
                    settings: &settings,
                },
                level,
                global_instruction_files(&provider),
            )?;
            app.out.emit(&json!({ "instructions": report }), |style| {
                let mut lines = vec![format!(
                    "{} in {} with {}",
                    style.bold("Instruction files"),
                    project.slug,
                    report.provider
                )];
                if report.files.is_empty() {
                    lines.push("  None found in the project.".into());
                }
                let width = report.files.iter().map(|f| f.path.len()).max().unwrap_or(0);
                for file in &report.files {
                    let mut note = file.reason.clone();
                    if let Some(first) = &file.same_as {
                        note.push_str(&format!("; same content as {first}"));
                    }
                    lines.push(format!(
                        "  {:<16} {:<width$}  {}",
                        loading_label(file.loading),
                        file.path,
                        style.dim(&note)
                    ));
                }
                for difference in &report.differences {
                    let place = if difference.directory.is_empty() {
                        "the project root".to_string()
                    } else {
                        format!("{}/", difference.directory)
                    };
                    lines.push(format!(
                        "  {} {} differ in {place}: Codex and Claude Code get different instructions there.",
                        style.yellow("Note:"),
                        difference.files.join(" and ")
                    ));
                }
                if !report.skills.is_empty() {
                    lines.push(format!("\n{}", style.bold("Skills")));
                    let width = report.skills.iter().map(|s| s.path.len()).max().unwrap_or(0);
                    for skill in &report.skills {
                        lines.push(format!(
                            "  {:<16} {:<width$}  {}",
                            loading_label(skill.loading),
                            skill.path,
                            style.dim(&skill.reason)
                        ));
                    }
                }
                if !report.contributing.is_empty() {
                    lines.push(format!(
                        "\n{} {}",
                        style.bold("Contributing guides (no agent reads these on its own):"),
                        report.contributing.join(", ")
                    ));
                }
                if !report.user_files.is_empty() {
                    lines.push(format!(
                        "\n{} {}",
                        style.bold("User files read in every project:"),
                        report.user_files.join(", ")
                    ));
                }
                lines.push(format!("\n{}", style.bold("Agent Runner adds")));
                lines.push(match (&report.prompt_pointer, report.context) {
                    (Some(pointer), _) => format!("  {pointer}"),
                    (None, ContextLevel::Minimal) => {
                        "  Nothing about instruction files (context level minimal).".into()
                    }
                    (None, ContextLevel::Standard) if report.files.is_empty() => {
                        "  Nothing about instruction files.".into()
                    }
                    (None, ContextLevel::Standard) => {
                        "  Nothing about instruction files: the provider reads every one that applies.".into()
                    }
                });
                lines.join("\n")
            });
        }
        ContextCommand::Show {
            task,
            budget,
            level,
            provider,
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
                None => context_level(app, &project)?,
            };
            let provider = provider
                .or_else(|| app.config.default_provider.clone())
                .map(|name| agent_runner_providers::adapter_id(&name, &app.config).unwrap_or(name));
            let settings = InstructionSettings::from_environment();
            let packet = context::build_packet(
                app.store()?,
                &project,
                &task,
                budget,
                level,
                provider.as_deref().map(|provider| ProviderInstructions {
                    provider,
                    settings: &settings,
                }),
            )?;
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
