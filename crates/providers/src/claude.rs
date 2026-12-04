use agent_runner_config::ProviderConfig;
use agent_runner_core::{Usage, UsageSource};
use agent_runner_process::{CapturedOutput, Termination};
use chrono::{TimeZone, Utc};
use serde_json::Value;

use crate::adapter::{Adapter, EventParser};
use crate::classify::classify_text;
use crate::types::{
    Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, Invocation,
    ProviderEvent,
};

pub struct ClaudeCode;

impl Adapter for ClaudeCode {
    fn id(&self) -> &str {
        "claude"
    }

    fn display_name(&self) -> &str {
        "Claude Code"
    }

    fn default_program(&self) -> &str {
        "claude"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            headless: true,
            streaming_events: true,
            session_resume: true,
            structured_final_output: true,
            usage_reporting: true,
            rate_limit_events: true,
            cost_reporting: true,
            sandboxing: false,
            permission_modes: true,
            cancellation: true,
            mcp: true,
            hooks: true,
            auth_status: true,
        }
    }

    fn invocation(&self, request: &ExecutionRequest, config: &ProviderConfig) -> Invocation {
        let mut args: Vec<String> = vec!["-p".into()];
        if !request.allowed_commands.is_empty() {
            args.push("--allowedTools".into());
            for command in &request.allowed_commands {
                let command = command.trim();
                for tool in ["Bash", "PowerShell"] {
                    args.push(format!("{tool}({command})"));
                    args.push(format!("{tool}({command}:*)"));
                }
            }
        }
        args.extend([
            "--output-format".into(),
            "stream-json".into(),
            "--verbose".into(),
            "--permission-mode".into(),
            if request.read_only {
                "plan".to_string()
            } else {
                config
                    .permission_mode
                    .clone()
                    .unwrap_or_else(|| "acceptEdits".into())
            },
        ]);
        if let Some(model) = request.model.as_ref().or(config.model.as_ref()) {
            args.push("--model".into());
            args.push(model.clone());
        }
        if let Some(session) = &request.resume_session {
            args.push("--resume".into());
            args.push(session.clone());
        }
        args.extend(config.extra_args.iter().cloned());
        Invocation {
            args,
            stdin: Some(request.prompt.clone()),
            env: Vec::new(),
        }
    }

    fn parser(&self) -> Box<dyn EventParser> {
        Box::new(ClaudeParser::default())
    }

    fn auth_status_args(&self) -> Option<Vec<String>> {
        Some(vec!["auth".into(), "status".into()])
    }

    fn interpret_auth_status(&self, output: &CapturedOutput) -> (Option<bool>, Option<String>) {
        match serde_json::from_str::<Value>(output.stdout.trim()) {
            Ok(value) => {
                let logged_in = value.get("loggedIn").and_then(Value::as_bool);
                let method = value
                    .get("authMethod")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                (logged_in, method)
            }
            Err(_) => (Some(output.success()), None),
        }
    }
}

#[derive(Default)]
pub struct ClaudeParser {
    session_id: Option<String>,
    model: Option<String>,
    final_message: Option<String>,
    last_text: Option<String>,
    usage: Option<Usage>,
    result_error: Option<String>,
    api_error_status: Option<i64>,
    rate_limited: Option<(Option<chrono::DateTime<Utc>>, String)>,
    commands: Vec<String>,
    files: Vec<String>,
    saw_result: bool,
    /// Shell commands waiting for their tool result, by tool_use id.
    pending_commands: Vec<(String, String)>,
}

fn tool_result_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn token(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

impl ClaudeParser {
    fn tool_event(&mut self, id: Option<&str>, name: &str, input: &Value) -> ProviderEvent {
        match name {
            "Bash" | "PowerShell" => {
                let command = input
                    .get("command")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.commands.push(command.clone());
                if let Some(id) = id {
                    self.pending_commands
                        .push((id.to_string(), command.clone()));
                }
                ProviderEvent::CommandExecuted {
                    command,
                    exit_code: None,
                    output: None,
                }
            }
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
                let path = input
                    .get("file_path")
                    .or_else(|| input.get("notebook_path"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                if !path.is_empty() && !self.files.contains(&path) {
                    self.files.push(path.clone());
                }
                ProviderEvent::FileChanged { path }
            }
            other => {
                let detail = [
                    "file_path",
                    "path",
                    "pattern",
                    "url",
                    "query",
                    "description",
                ]
                .iter()
                .find_map(|key| input.get(*key).and_then(Value::as_str))
                .unwrap_or_default()
                .chars()
                .take(200)
                .collect();
                ProviderEvent::ToolUse {
                    tool: other.to_string(),
                    detail,
                }
            }
        }
    }
}

impl EventParser for ClaudeParser {
    fn on_line(&mut self, line: &str) -> Vec<ProviderEvent> {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        match event.get("type").and_then(Value::as_str) {
            Some("system") if event.get("subtype").and_then(Value::as_str) == Some("init") => {
                self.session_id = event
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.model = event
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(id) = &self.session_id {
                    events.push(ProviderEvent::SessionStarted {
                        native_session_id: id.clone(),
                        model: self.model.clone(),
                    });
                }
            }
            Some("assistant") => {
                let content = event
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for block in content {
                    match block.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            if let Some(text) = block.get("text").and_then(Value::as_str)
                                && !text.trim().is_empty()
                            {
                                self.last_text = Some(text.to_string());
                                events.push(ProviderEvent::Message {
                                    text: text.chars().take(2_000).collect(),
                                });
                            }
                        }
                        Some("tool_use") => {
                            let name = block
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or("tool")
                                .to_string();
                            let input = block.get("input").cloned().unwrap_or(Value::Null);
                            let id = block.get("id").and_then(Value::as_str);
                            events.push(self.tool_event(id, &name, &input));
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                let content = event
                    .pointer("/message/content")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                for block in content {
                    if block.get("type").and_then(Value::as_str) != Some("tool_result") {
                        continue;
                    }
                    let Some(id) = block.get("tool_use_id").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(index) = self
                        .pending_commands
                        .iter()
                        .position(|(known, _)| known == id)
                    else {
                        continue;
                    };
                    let (_, command) = self.pending_commands.remove(index);
                    events.push(ProviderEvent::CommandOutput {
                        command,
                        output: tool_result_text(block.get("content")),
                        failed: block.get("is_error").and_then(Value::as_bool) == Some(true),
                    });
                }
            }
            Some("rate_limit_event") => {
                let info = event.get("rate_limit_info").cloned().unwrap_or(Value::Null);
                let status = info
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string();
                let resets_at = info
                    .get("resetsAt")
                    .and_then(Value::as_i64)
                    .and_then(|seconds| Utc.timestamp_opt(seconds, 0).single());
                let limit_type = info
                    .get("rateLimitType")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let utilization = limit_type
                    .as_ref()
                    .and_then(|kind| info.pointer(&format!("/unifiedWindows/{kind}/utilization")))
                    .and_then(Value::as_f64);
                if status != "allowed" && status != "allowed_warning" {
                    self.rate_limited = Some((
                        resets_at,
                        format!(
                            "{} limit {status}",
                            limit_type.clone().unwrap_or_else(|| "usage".into())
                        ),
                    ));
                }
                events.push(ProviderEvent::RateLimit {
                    status,
                    limit_type,
                    resets_at,
                    utilization,
                });
            }
            Some("result") => {
                self.saw_result = true;
                self.session_id = event
                    .get("session_id")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or(self.session_id.take());
                self.final_message = event
                    .get("result")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.api_error_status = event.get("api_error_status").and_then(Value::as_i64);
                let is_error = event
                    .get("is_error")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let subtype = event
                    .get("subtype")
                    .and_then(Value::as_str)
                    .unwrap_or("success");
                if is_error || subtype != "success" {
                    let text = self.final_message.clone().filter(|text| !text.is_empty());
                    self.result_error = Some(match (text, subtype) {
                        (Some(text), "success") => text,
                        (Some(text), subtype) => format!("{subtype}: {text}"),
                        (None, subtype) => format!("Claude Code reported {subtype}"),
                    });
                }
                if let Some(usage) = event.get("usage") {
                    let parsed = Usage {
                        input_tokens: token(usage, "input_tokens"),
                        output_tokens: token(usage, "output_tokens"),
                        cache_read_tokens: token(usage, "cache_read_input_tokens"),
                        cache_write_tokens: token(usage, "cache_creation_input_tokens"),
                        cost_usd: event.get("total_cost_usd").and_then(Value::as_f64),
                        source: UsageSource::ProviderReported,
                    };
                    events.push(ProviderEvent::Usage {
                        usage: parsed.clone(),
                    });
                    self.usage = Some(parsed);
                }
            }
            _ => {}
        }
        events
    }

    fn finish(self: Box<Self>, output: &CapturedOutput) -> ExecutionOutcome {
        let now = Utc::now();
        let failure = match &output.termination {
            Termination::Cancelled => Some(Failure {
                kind: FailureKind::Cancelled,
                message: "execution cancelled".into(),
                retry_at: None,
            }),
            Termination::TimedOut => Some(Failure {
                kind: FailureKind::Timeout,
                message: "session exceeded its time limit".into(),
                retry_at: None,
            }),
            Termination::Exited(code) => {
                if let Some((retry_at, message)) = &self.rate_limited {
                    Some(Failure {
                        kind: FailureKind::UsageLimit,
                        message: message.clone(),
                        retry_at: *retry_at,
                    })
                } else if let Some(error) = &self.result_error {
                    let status_kind = match self.api_error_status {
                        Some(429) => Some(FailureKind::RateLimit),
                        Some(401 | 403) => Some(FailureKind::Authentication),
                        Some(500..=599) => Some(FailureKind::ProviderOutage),
                        _ => None,
                    };
                    let classified = classify_text(error, now);
                    Some(match (status_kind, classified) {
                        (Some(kind), classified) => Failure {
                            kind,
                            message: error.chars().take(400).collect(),
                            retry_at: classified.and_then(|c| c.retry_at),
                        },
                        (None, Some(classified)) => classified,
                        (None, None) => Failure {
                            kind: FailureKind::Execution,
                            message: error.chars().take(400).collect(),
                            retry_at: None,
                        },
                    })
                } else if *code != Some(0) || !self.saw_result {
                    let text = format!(
                        "{}\n{}",
                        output.stderr,
                        output
                            .stdout
                            .lines()
                            .rev()
                            .take(5)
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                    Some(classify_text(&text, now).unwrap_or(Failure {
                        kind: if self.saw_result {
                            FailureKind::Execution
                        } else {
                            FailureKind::Crash
                        },
                        message: format!(
                            "Claude Code exited with {} before reporting a result: {}",
                            code.map(|c| c.to_string()).unwrap_or_else(|| "a signal".into()),
                            agent_runner_process::first_line(&output.stderr)
                        ),
                        retry_at: None,
                    }))
                } else {
                    None
                }
            }
        };
        ExecutionOutcome {
            succeeded: failure.is_none(),
            final_message: self.final_message.or(self.last_text),
            native_session_id: self.session_id,
            model: self.model,
            usage: self.usage.unwrap_or_default(),
            failure,
            commands: self.commands,
            files_touched: self.files,
            duration_ms: output.duration.as_millis() as u64,
            exit_code: output.exit_code(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_output_is_matched_to_its_command() {
        let mut parser = ClaudeParser::default();
        let started = parser.on_line(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t9","name":"Bash","input":{"command":"cargo test"}}]}}"#);
        assert!(
            matches!(&started[0], ProviderEvent::CommandExecuted { command, .. } if command == "cargo test")
        );
        let finished = parser.on_line(r#"{"type":"user","message":{"role":"user","content":[{"tool_use_id":"t9","type":"tool_result","content":[{"type":"text","text":"test result: FAILED"}],"is_error":true}]}}"#);
        assert_eq!(
            finished,
            vec![ProviderEvent::CommandOutput {
                command: "cargo test".into(),
                output: "test result: FAILED".into(),
                failed: true,
            }]
        );
        let unrelated = parser.on_line(r#"{"type":"user","message":{"content":[{"tool_use_id":"t1","type":"tool_result","content":"file read"}]}}"#);
        assert!(unrelated.is_empty());
    }
    use std::time::Duration;

    const SUCCESS: &str = include_str!("../tests/fixtures/claude-success.jsonl");
    const LIMITED: &str = include_str!("../tests/fixtures/claude-usage-limit.jsonl");

    fn run(fixture: &str, code: i32) -> (Vec<ProviderEvent>, ExecutionOutcome) {
        let mut parser: Box<dyn EventParser> = Box::new(ClaudeParser::default());
        let events: Vec<ProviderEvent> = fixture
            .lines()
            .flat_map(|line| parser.on_line(line))
            .collect();
        let output = CapturedOutput {
            termination: Termination::Exited(Some(code)),
            stdout: fixture.to_string(),
            stderr: String::new(),
            duration: Duration::from_millis(10),
        };
        (events, parser.finish(&output))
    }

    #[test]
    fn parses_successful_session() {
        let (events, outcome) = run(SUCCESS, 0);
        assert!(outcome.succeeded);
        assert_eq!(
            outcome.native_session_id.as_deref(),
            Some("11111111-2222-3333-4444-555555555555")
        );
        assert_eq!(outcome.usage.output_tokens, Some(74));
        assert_eq!(outcome.usage.cache_read_tokens, Some(14898));
        assert_eq!(outcome.files_touched, vec!["src/lib.rs".to_string()]);
        assert_eq!(outcome.commands, vec!["cargo test".to_string()]);
        assert!(
            outcome
                .final_message
                .as_deref()
                .is_some_and(|m| m.contains("agent-runner-result"))
        );
        assert!(events.iter().any(
            |event| matches!(event, ProviderEvent::RateLimit { status, .. } if status == "allowed")
        ));
    }

    #[test]
    fn rejected_rate_limit_event_becomes_usage_limit_with_reset_time() {
        let (_, outcome) = run(LIMITED, 1);
        let failure = outcome.failure.expect("failure");
        assert_eq!(failure.kind, FailureKind::UsageLimit);
        assert_eq!(failure.retry_at.map(|t| t.timestamp()), Some(1_796_067_000));
    }

    #[test]
    fn missing_result_is_a_crash() {
        let (_, outcome) = run(
            "{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"x\"}",
            0,
        );
        assert_eq!(outcome.failure.map(|f| f.kind), Some(FailureKind::Crash));
    }

    #[test]
    fn builds_headless_invocation_with_prompt_on_stdin() {
        let request = ExecutionRequest {
            cwd: ".".into(),
            prompt: "do it".into(),
            model: None,
            resume_session: Some("abc".into()),
            timeout: Duration::from_secs(60),
            prompt_file: None,
            allowed_commands: Vec::new(),
            read_only: false,
        };
        let invocation = ClaudeCode.invocation(&request, &ProviderConfig::default());
        assert_eq!(invocation.stdin.as_deref(), Some("do it"));
        assert!(
            invocation
                .args
                .windows(2)
                .any(|pair| pair == ["--resume", "abc"])
        );
        assert!(
            invocation
                .args
                .windows(2)
                .any(|pair| pair == ["--permission-mode", "acceptEdits"])
        );
    }
}
