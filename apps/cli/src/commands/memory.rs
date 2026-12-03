use agent_runner_core::{MemoryKind, Provenance};
use agent_runner_engine::organizer;
use agent_runner_store::NewMemory;
use serde_json::json;

use crate::app::App;
use crate::cli::MemoryCommand;
use crate::error::{CliError, CliResult};
use crate::output::{relative_time, table};

fn kinds(values: &[String]) -> CliResult<Vec<MemoryKind>> {
    Ok(values
        .iter()
        .map(|value| value.parse::<MemoryKind>())
        .collect::<Result<Vec<_>, _>>()?)
}

pub fn run(app: &mut App, command: MemoryCommand) -> CliResult {
    let project = app.project()?;
    match command {
        MemoryCommand::Add {
            title,
            body,
            kind,
            tags,
            task,
            source,
        } => {
            let kind = kind.parse::<MemoryKind>()?;
            let task_id = match task {
                Some(key) => Some(organizer::resolve_task(app.store()?, &project, &key)?.id),
                None => None,
            };
            let (memory, created) = app.store()?.add_memory(&NewMemory {
                project_id: project.id,
                kind,
                title,
                body,
                tags,
                provenance: Provenance {
                    origin: "user".into(),
                    reference: source,
                    session_id: None,
                    run_id: None,
                },
                task_id,
            })?;
            app.out
                .emit(&json!({ "memory": memory, "created": created }), |style| {
                    if created {
                        format!(
                            "{} memory #{} ({})",
                            style.green("Saved"),
                            memory.id,
                            memory.kind
                        )
                    } else {
                        format!(
                            "An identical memory already exists (#{}); refreshed its timestamp",
                            memory.id
                        )
                    }
                });
        }
        MemoryCommand::Search { query, kind, limit } => {
            let embedder =
                agent_runner_engine::semantic::Embedder::from_config(&app.config.memory)?;
            if kind.is_empty()
                && let Some(embedder) = embedder
            {
                let result = agent_runner_engine::knowledge::search_with(
                    app.store()?,
                    &project,
                    &query,
                    limit,
                    Some(&embedder),
                )?;
                if let Some(note) = &result.note {
                    app.out.progress(note);
                }
                let hits: Vec<_> = result
                    .hits
                    .into_iter()
                    .filter(|hit| hit.reference.starts_with("memory:"))
                    .take(limit)
                    .collect();
                app.out.emit(&hits, |style| {
                    if hits.is_empty() {
                        return "No memories matched.".to_string();
                    }
                    hits.iter()
                        .map(|hit| {
                            let score = hit
                                .similarity
                                .map(|s| format!(" {:.2}", s))
                                .unwrap_or_default();
                            format!(
                                "{:<12} {:<22}{} {}
       {}",
                                hit.reference,
                                style.dim(&hit.kind),
                                style.dim(&score),
                                style.bold(&hit.title),
                                style.dim(&hit.snippet)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(
                            "
",
                        )
                });
                return Ok(());
            }
            let hits = app
                .store()?
                .search_memories(project.id, &query, &kinds(&kind)?, limit)?;
            app.out.emit(&hits, |style| {
                if hits.is_empty() {
                    return "No memories matched.".to_string();
                }
                hits.iter()
                    .map(|hit| {
                        let stale = if hit.memory.stale {
                            style.yellow(" stale")
                        } else {
                            String::new()
                        };
                        format!(
                            "#{:<5} {:<14} {}{stale}\n       {}",
                            hit.memory.id,
                            hit.memory.kind.to_string(),
                            style.bold(&hit.memory.title),
                            style.dim(&hit.snippet)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        }
        MemoryCommand::List { kind, limit } => {
            let memories = app
                .store()?
                .list_memories(project.id, &kinds(&kind)?, None, limit)?;
            app.out.emit(&memories, |style| {
                if memories.is_empty() {
                    return "No memories recorded for this project.".to_string();
                }
                let rows: Vec<Vec<String>> = memories
                    .iter()
                    .map(|memory| {
                        vec![
                            format!("#{}", memory.id),
                            memory.kind.to_string(),
                            memory.title.clone(),
                            memory.provenance.origin.clone(),
                            if memory.stale {
                                style.yellow("stale")
                            } else {
                                String::new()
                            },
                            relative_time(memory.updated_at),
                        ]
                    })
                    .collect();
                table(
                    &["id", "kind", "title", "origin", "", "updated"],
                    &rows,
                    style,
                )
            });
        }
        MemoryCommand::Show { id } => {
            let memory = app.store()?.memory(id)?;
            if memory.project_id != project.id {
                return Err(CliError::not_found(format!(
                    "memory #{id} does not belong to {}",
                    project.slug
                )));
            }
            app.out.emit(&memory, |style| {
                let mut lines = vec![
                    format!(
                        "{} {}",
                        style.bold(&format!("#{}", memory.id)),
                        style.bold(&memory.title)
                    ),
                    format!(
                        "{} · origin {} · updated {}",
                        memory.kind,
                        memory.provenance.origin,
                        relative_time(memory.updated_at)
                    ),
                ];
                if let Some(reference) = &memory.provenance.reference {
                    lines.push(format!("source {reference}"));
                }
                if memory.stale {
                    lines.push(style.yellow("marked stale"));
                }
                lines.push(String::new());
                lines.push(memory.body.clone());
                lines.join("\n")
            });
        }
        MemoryCommand::Forget { id } => {
            app.store()?.delete_memory(project.id, id)?;
            app.out.emit(&json!({ "deleted": id }), |_| {
                format!("Deleted memory #{id}")
            });
        }
        MemoryCommand::Stale { id, clear } => {
            app.store()?.memory(id)?;
            app.store()?.set_memory_stale(project.id, id, !clear)?;
            app.out.emit(&json!({ "id": id, "stale": !clear }), |_| {
                if clear {
                    format!("Memory #{id} is current again")
                } else {
                    format!("Marked memory #{id} as stale")
                }
            });
        }
        MemoryCommand::Prune {
            older_than_days,
            kind,
        } => {
            let kinds = if kind.is_empty() {
                vec![MemoryKind::Working, MemoryKind::Episodic]
            } else {
                kinds(&kind)?
            };
            let before = chrono::Utc::now() - chrono::Duration::days(i64::from(older_than_days));
            let count = app
                .store()?
                .mark_memories_stale_before(project.id, &kinds, before)?;
            app.out.emit(&json!({ "marked_stale": count }), |_| {
                format!("Marked {count} memories older than {older_than_days} days as stale (they are kept but ranked last)")
            });
        }
        MemoryCommand::Export { output } => {
            let memories = app
                .store()?
                .list_memories(project.id, &[], None, usize::MAX)?;
            let document = json!({ "schema": "agent-runner.memory/v1", "project": project.slug, "memories": memories });
            match output {
                Some(path) => {
                    std::fs::write(
                        &path,
                        serde_json::to_string_pretty(&document).unwrap_or_default(),
                    )?;
                    app.out
                        .emit(&json!({ "exported": memories.len(), "path": path }), |_| {
                            format!("Exported {} memories to {}", memories.len(), path.display())
                        });
                }
                None => println!(
                    "{}",
                    serde_json::to_string_pretty(&document).unwrap_or_default()
                ),
            }
        }
    }
    Ok(())
}
