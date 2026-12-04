use serde_json::json;

use crate::app::App;
use crate::cli::SessionCommand;
use crate::commands::run::short;
use crate::error::{CliError, CliResult};
use crate::output::{relative_time, table};

const DIFF_BYTES: usize = 8 * 1024 * 1024;

/// New input including cache writes; cache reads are shown on their own.
fn new_input(usage: &agent_runner_core::Usage) -> Option<u64> {
    let parts = [usage.input_tokens, usage.cache_write_tokens];
    parts
        .iter()
        .any(Option::is_some)
        .then(|| parts.iter().flatten().sum())
}

fn tokens(value: Option<u64>) -> String {
    value.map(|v| v.to_string()).unwrap_or_else(|| "-".into())
}

pub fn run(app: &mut App, command: SessionCommand) -> CliResult {
    match command {
        SessionCommand::List { all, limit } => {
            let project_id = if all { None } else { Some(app.project()?.id) };
            let sessions = app.store()?.list_sessions(project_id, limit)?;
            app.out.emit(&sessions, |style| {
                if sessions.is_empty() {
                    return "No sessions recorded.".to_string();
                }
                let rows: Vec<Vec<String>> = sessions
                    .iter()
                    .map(|session| {
                        let duration = session
                            .ended_at
                            .map(|end| format!("{}s", (end - session.started_at).num_seconds()))
                            .unwrap_or_else(|| "running".into());
                        vec![
                            short(&session.id).to_string(),
                            session.provider.clone(),
                            style.status(session.status.as_str()),
                            session.objective.clone().unwrap_or_default(),
                            duration,
                            format!(
                                "{}/{}/{}",
                                tokens(new_input(&session.usage)),
                                tokens(session.usage.cache_read_tokens),
                                tokens(session.usage.output_tokens)
                            ),
                            relative_time(session.started_at),
                        ]
                    })
                    .collect();
                table(
                    &[
                        "session",
                        "provider",
                        "status",
                        "objective",
                        "duration",
                        "new in/cached/out",
                        "started",
                    ],
                    &rows,
                    style,
                )
            });
            Ok(())
        }
        SessionCommand::Show { id } => {
            let session = app.store()?.session(&id)?;
            let events = app.store()?.session_events(&session.id, 0, 2_000)?;
            app.out
                .emit(&json!({ "session": session, "events": events }), |style| {
                    let usage = &session.usage;
                    let mut lines = vec![
                        format!(
                            "{} {} {}",
                            style.bold("session"),
                            session.id,
                            style.status(session.status.as_str())
                        ),
                        format!(
                            "provider   {}{}",
                            session.provider,
                            session
                                .model
                                .as_ref()
                                .map(|m| format!(" ({m})"))
                                .unwrap_or_default()
                        ),
                        format!(
                            "objective  {}",
                            session.objective.clone().unwrap_or_default()
                        ),
                        format!(
                            "started    {}",
                            session.started_at.format("%Y-%m-%d %H:%M:%S UTC")
                        ),
                        format!(
                            "tokens     in {} · out {} · cache read {} · cache write {} ({})",
                            tokens(usage.input_tokens),
                            tokens(usage.output_tokens),
                            tokens(usage.cache_read_tokens),
                            tokens(usage.cache_write_tokens),
                            usage.source
                        ),
                    ];
                    if let Some(cost) = usage.cost_usd {
                        lines.push(format!(
                            "cost       ${cost:.4} {}",
                            style.dim("(provider-reported list-price estimate, not a bill)")
                        ));
                    }
                    if let Some(native) = &session.native_session_id {
                        lines.push(format!("native id  {native}"));
                    }
                    if let Some(reason) = &session.exit_reason {
                        lines.push(format!("exit       {reason}"));
                    }
                    if let Some(summary) = &session.summary {
                        lines.push(format!("\n{summary}"));
                    }
                    if !session.files_changed.is_empty() {
                        lines.push(format!("\n{}", style.bold("Files changed")));
                        lines.extend(session.files_changed.iter().map(|f| format!("  {f}")));
                    }
                    if !events.is_empty() {
                        lines.push(format!("\n{}", style.bold("Activity")));
                        for event in &events {
                            let first = event.message.lines().next().unwrap_or_default();
                            let shown: String = first.chars().take(200).collect();
                            let cut = shown.len() < event.message.trim_end().len();
                            lines.push(format!(
                                "  {} {:<20} {shown}{}",
                                style.dim(&event.created_at.format("%H:%M:%S").to_string()),
                                event.kind,
                                if cut { " …" } else { "" }
                            ));
                        }
                    }
                    lines.join("\n")
                });
            Ok(())
        }
        SessionCommand::Diff { id, stat } => {
            let session = app.store()?.session(&id)?;
            let diff = agent_runner_engine::diff::session_diff(app.store()?, &session, DIFF_BYTES)?;
            if let Some(reason) = &diff.unavailable {
                return Err(CliError::not_found(reason.clone()));
            }
            app.out.emit(&json!(diff), |style| {
                if diff.files.is_empty() {
                    return "The session didn't change any files.".to_string();
                }
                let count = |value: Option<u64>| value.map_or("-".to_string(), |v| v.to_string());
                let mut lines: Vec<String> = diff
                    .files
                    .iter()
                    .map(|file| {
                        format!(
                            "{} {}  {}",
                            style.green(&format!("{:>6}", format!("+{}", count(file.additions)))),
                            style.red(&format!("{:>6}", format!("-{}", count(file.deletions)))),
                            file.path
                        )
                    })
                    .collect();
                if !stat {
                    lines.push(String::new());
                    lines.push(diff.patch.trim_end().to_string());
                    if diff.truncated {
                        lines.push(format!(
                            "\n[diff truncated; the full diff is `git diff {} {}` in the project]",
                            session.start_tree.as_deref().unwrap_or_default(),
                            session.end_tree.as_deref().unwrap_or_default()
                        ));
                    }
                }
                lines.join("\n")
            });
            Ok(())
        }
        SessionCommand::Log { id, tail } => {
            let session = app.store()?.session(&id)?;
            let path = session
                .log_path
                .ok_or_else(|| CliError::not_found("this session has no recorded log"))?;
            let text = std::fs::read_to_string(&path)
                .map_err(|error| CliError::not_found(format!("cannot read {path}: {error}")))?;
            let lines: Vec<&str> = text.lines().collect();
            let start = tail.map(|n| lines.len().saturating_sub(n)).unwrap_or(0);
            for line in &lines[start..] {
                println!("{line}");
            }
            Ok(())
        }
    }
}
