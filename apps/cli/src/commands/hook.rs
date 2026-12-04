use std::io::Read;
use std::path::Path;

use agent_runner_config::normalize_path;
use agent_runner_core::{OperatingMode, SessionOrigin, SessionStatus, Usage, UsageSource};
use agent_runner_engine::knowledge;
use agent_runner_store::{NewEvent, NewSession, SessionOutcome};
use serde_json::Value;

use crate::app::App;
use crate::error::CliResult;

const MAX_INJECTED_CHARS: usize = 2_000;

#[derive(Debug, Default, PartialEq)]
pub struct TranscriptSummary {
    pub model: Option<String>,
    pub usage: Usage,
    pub files: Vec<String>,
    pub commands: usize,
}

pub fn summarize_transcript(text: &str) -> TranscriptSummary {
    let mut summary = TranscriptSummary::default();
    // Claude Code writes one transcript line per content block of a response, each carrying
    // the same usage, so usage is kept per message id and the last copy wins.
    let mut by_message: Vec<(Option<String>, [u64; 4])> = Vec::new();
    let mut saw_usage = false;
    for line in text.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(message) = entry.get("message") else {
            continue;
        };
        if let Some(model) = message.get("model").and_then(Value::as_str) {
            summary.model = Some(model.to_string());
        }
        if let Some(usage) = message.get("usage") {
            saw_usage = true;
            let mut values = [0u64; 4];
            for (index, key) in [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .iter()
            .enumerate()
            {
                values[index] = usage.get(*key).and_then(Value::as_u64).unwrap_or(0);
            }
            let id = message
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_string);
            match by_message
                .iter_mut()
                .find(|(known, _)| id.is_some() && *known == id)
            {
                Some((_, existing)) => *existing = values,
                None => by_message.push((id, values)),
            }
        }
        for block in message
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            match block.get("name").and_then(Value::as_str) {
                Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit") => {
                    if let Some(path) = block.pointer("/input/file_path").and_then(Value::as_str)
                        && !summary.files.iter().any(|known| known == path)
                    {
                        summary.files.push(path.to_string());
                    }
                }
                Some("Bash" | "PowerShell") => summary.commands += 1,
                _ => {}
            }
        }
    }
    if saw_usage {
        let mut totals = [0u64; 4];
        for (_, values) in &by_message {
            for (total, value) in totals.iter_mut().zip(values) {
                *total += value;
            }
        }
        summary.usage = Usage {
            input_tokens: Some(totals[0]),
            output_tokens: Some(totals[1]),
            cache_read_tokens: Some(totals[2]),
            cache_write_tokens: Some(totals[3]),
            cost_usd: None,
            source: UsageSource::ProviderReported,
        };
    }
    summary
}

fn handle_claude(app: &mut App, input: &Value) -> CliResult<Option<String>> {
    if std::env::var_os("AGENT_RUNNER_SESSION").is_some() {
        return Ok(None);
    }
    let event = input
        .get("hook_event_name")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(native_id) = input.get("session_id").and_then(Value::as_str) else {
        return Ok(None);
    };
    let Some(cwd) = input.get("cwd").and_then(Value::as_str) else {
        return Ok(None);
    };
    let path = normalize_path(Path::new(cwd)).unwrap_or_else(|_| cwd.into());
    let Some(project) = app.store()?.project_containing(&path.to_string_lossy())? else {
        return Ok(None);
    };
    let store = app.store()?;
    let existing = store.session_by_native_id("claude", native_id)?;
    match event {
        "SessionStart" => {
            if existing.is_none() {
                let session = store.create_session(&NewSession {
                    project_id: project.id,
                    run_id: None,
                    task_id: None,
                    provider: "claude".into(),
                    model: None,
                    origin: SessionOrigin::Hook,
                    objective: None,
                    attempt: 1,
                    log_path: input
                        .get("transcript_path")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    native_session_id: Some(native_id.to_string()),
                    start_tree: None,
                })?;
                store.add_event(&NewEvent {
                    project_id: Some(project.id),
                    session_id: Some(session.id),
                    kind: "session.started".into(),
                    message: format!(
                        "Claude Code session started ({})",
                        input
                            .get("source")
                            .and_then(Value::as_str)
                            .unwrap_or("startup")
                    ),
                    ..NewEvent::default()
                })?;
            }
            if project.mode == OperatingMode::Observer {
                return Ok(None);
            }
            let mut handoff = knowledge::handoff(store, &project)?;
            if handoff.chars().count() > MAX_INJECTED_CHARS {
                handoff = handoff.chars().take(MAX_INJECTED_CHARS).collect::<String>()
                    + "\n[truncated; use the agent-runner MCP tools for details]";
            }
            Ok(Some(format!(
                "Agent Runner tracks this project ({}).\n\n{handoff}",
                project.slug
            )))
        }
        "SessionEnd" | "Stop" => {
            let Some(session) = existing else {
                return Ok(None);
            };
            let transcript = input
                .get("transcript_path")
                .and_then(Value::as_str)
                .and_then(|path| std::fs::read_to_string(path).ok())
                .map(|text| summarize_transcript(&text))
                .unwrap_or_default();
            let ending = event == "SessionEnd";
            store.finish_session(
                &session.id,
                &SessionOutcome {
                    status: Some(if ending {
                        SessionStatus::Succeeded
                    } else {
                        SessionStatus::Running
                    }),
                    exit_reason: ending.then(|| {
                        input
                            .get("reason")
                            .and_then(Value::as_str)
                            .unwrap_or("ended")
                            .to_string()
                    }),
                    native_session_id: None,
                    model: transcript.model.clone(),
                    usage: transcript.usage.clone(),
                    files_changed: transcript.files.clone(),
                    summary: None,
                    end_tree: None,
                },
            )?;
            if ending {
                store.add_event(&NewEvent {
                    project_id: Some(project.id),
                    session_id: Some(session.id),
                    kind: "session.ended".into(),
                    message: format!(
                        "Claude Code session ended · {} file(s) edited · {} command(s)",
                        transcript.files.len(),
                        transcript.commands
                    ),
                    ..NewEvent::default()
                })?;
            }
            Ok(None)
        }
        _ => Ok(None),
    }
}

pub fn run(app: &mut App, provider: &str) -> CliResult {
    let mut raw = String::new();
    std::io::stdin().read_to_string(&mut raw)?;
    let Ok(input) = serde_json::from_str::<Value>(&raw) else {
        return Ok(());
    };
    let result = match provider {
        "claude" => handle_claude(app, &input),
        _ => Ok(None),
    };
    match result {
        Ok(Some(context)) => println!("{context}"),
        Ok(None) => {}
        Err(error) => eprintln!("agent-runner hook: {}", error.message),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summarizes_usage_and_edits_from_transcripts() {
        let transcript = r#"{"type":"user","message":{"content":"hi"}}
{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":100},"content":[{"type":"tool_use","name":"Edit","input":{"file_path":"src/a.rs"}}]}}
{"type":"assistant","message":{"model":"claude-opus-5-5","usage":{"input_tokens":3,"output_tokens":7},"content":[{"type":"tool_use","name":"Bash","input":{"command":"cargo test"}},{"type":"tool_use","name":"Edit","input":{"file_path":"src/a.rs"}}]}}
not json"#;
        let summary = summarize_transcript(transcript);
        assert_eq!(summary.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(summary.usage.input_tokens, Some(13));
        assert_eq!(summary.usage.output_tokens, Some(12));
        assert_eq!(summary.usage.cache_read_tokens, Some(100));
        assert_eq!(summary.files, vec!["src/a.rs".to_string()]);
        assert_eq!(summary.commands, 1);
    }

    #[test]
    fn content_blocks_of_one_response_are_counted_once() {
        let transcript = r#"{"type":"assistant","message":{"id":"msg_1","usage":{"input_tokens":4,"output_tokens":2,"cache_read_input_tokens":900},"content":[{"type":"text","text":"Looking"}]}}
{"type":"assistant","message":{"id":"msg_1","usage":{"input_tokens":4,"output_tokens":30,"cache_read_input_tokens":900},"content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}
{"type":"assistant","message":{"id":"msg_2","usage":{"input_tokens":6,"output_tokens":8,"cache_read_input_tokens":950},"content":[{"type":"text","text":"Done"}]}}"#;
        let summary = summarize_transcript(transcript);
        assert_eq!(summary.usage.input_tokens, Some(10));
        assert_eq!(summary.usage.output_tokens, Some(38));
        assert_eq!(summary.usage.cache_read_tokens, Some(1_850));
    }
}
