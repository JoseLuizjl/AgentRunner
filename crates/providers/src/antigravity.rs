use agent_runner_config::ProviderConfig;
use agent_runner_core::{Usage, UsageSource};
use agent_runner_process::{CapturedOutput, Termination};
use chrono::Utc;
use serde_json::{Value, json};

use crate::adapter::{Adapter, EventParser};
use crate::classify::classify_text;
use crate::types::{
    Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, Invocation,
    ProviderEvent,
};

const MAX_INLINE_PROMPT: usize = 24_000;

pub struct Antigravity;

fn spill_prompt(prompt: &str) -> Option<std::path::PathBuf> {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "agent-runner-prompt-{}-{nanos}.md",
        std::process::id()
    ));
    std::fs::write(&path, prompt).ok().map(|_| path)
}

impl Adapter for Antigravity {
    fn id(&self) -> &str {
        "antigravity"
    }

    fn display_name(&self) -> &str {
        "Antigravity"
    }

    fn default_program(&self) -> &str {
        "agy"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            headless: true,
            streaming_events: true,
            session_resume: false,
            structured_final_output: true,
            usage_reporting: true,
            rate_limit_events: false,
            cost_reporting: false,
            sandboxing: false,
            permission_modes: true,
            cancellation: true,
            mcp: false,
            hooks: false,
            auth_status: false,
        }
    }

    fn invocation(&self, request: &ExecutionRequest, config: &ProviderConfig) -> Invocation {
        let mode = if request.read_only {
            Some("plan".to_string())
        } else {
            config.permission_mode.clone()
        };
        let mut args: Vec<String> = vec!["--output-format".into(), "stream-json".into()];
        if let Some(mode) = mode {
            args.push("--mode".into());
            args.push(mode);
        }
        if !request.allowed_commands.is_empty() {
            let rules: Vec<String> = request
                .allowed_commands
                .iter()
                .map(|command| format!("command({command})"))
                .collect();
            args.push("--settings".into());
            args.push(json!({ "permissions": { "allow": rules } }).to_string());
        }
        if let Some(model) = request.model.as_ref().or(config.model.as_ref()) {
            args.push("--model".into());
            args.push(model.clone());
        }
        args.extend(config.extra_args.iter().cloned());
        let prompt_file = if request.prompt.len() > MAX_INLINE_PROMPT {
            request
                .prompt_file
                .clone()
                .or_else(|| spill_prompt(&request.prompt))
        } else {
            None
        };
        let prompt = match &prompt_file {
            Some(file) => {
                if let Some(directory) = file.parent() {
                    args.push("--add-dir".into());
                    args.push(directory.to_string_lossy().to_string());
                }
                format!(
                    "Your complete instructions are in the file {}. Read the whole file first and carry out those instructions exactly; do not edit that file.",
                    file.display()
                )
            }
            _ => request.prompt.clone(),
        };
        args.push("-p".into());
        args.push(prompt);
        Invocation {
            args,
            stdin: None,
            env: Vec::new(),
        }
    }

    fn parser(&self) -> Box<dyn EventParser> {
        Box::new(AntigravityParser::default())
    }
}

#[derive(Default)]
pub struct AntigravityParser {
    conversation_id: Option<String>,
    response: Option<String>,
    usage: Option<Usage>,
    status: Option<String>,
    error: Option<String>,
    denied: Vec<String>,
    commands: Vec<String>,
    files: Vec<String>,
}

fn tool_path(info: &Value) -> Option<String> {
    let parameters = info.get("parameters")?;
    ["Path", "TargetFile", "AbsolutePath", "path", "file_path"]
        .iter()
        .find_map(|key| parameters.get(*key).and_then(Value::as_str))
        .map(str::to_string)
}

impl EventParser for AntigravityParser {
    fn on_line(&mut self, line: &str) -> Vec<ProviderEvent> {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        match event.get("event").and_then(Value::as_str) {
            Some("init") => {
                if let Some(id) = event.get("conversation_id").and_then(Value::as_str) {
                    self.conversation_id = Some(id.to_string());
                    events.push(ProviderEvent::SessionStarted {
                        native_session_id: id.to_string(),
                        model: None,
                    });
                }
            }
            Some("step_update") => {
                let step = event.get("step_update").cloned().unwrap_or(Value::Null);
                let done = step.get("state").and_then(Value::as_str) == Some("DONE");
                if done && step.get("step_type").and_then(Value::as_str) == Some("tool") {
                    let tool = step
                        .get("tool_name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let info = step.get("tool_info").cloned().unwrap_or(Value::Null);
                    if tool == "run_command" {
                        let command = info
                            .pointer("/parameters/CommandLine")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        self.commands.push(command.clone());
                        events.push(ProviderEvent::CommandExecuted {
                            command,
                            exit_code: None,
                            output: None,
                        });
                    } else if ["write", "edit", "replace", "create"]
                        .iter()
                        .any(|verb| tool.contains(verb))
                    {
                        if let Some(path) = tool_path(&info) {
                            if !self.files.contains(&path) {
                                self.files.push(path.clone());
                            }
                            events.push(ProviderEvent::FileChanged { path });
                        }
                    } else {
                        events.push(ProviderEvent::ToolUse {
                            tool,
                            detail: String::new(),
                        });
                    }
                }
            }
            Some("result") => {
                let result = event.get("result").cloned().unwrap_or(Value::Null);
                self.status = result
                    .get("status")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                self.error = result
                    .get("error")
                    .and_then(Value::as_str)
                    .filter(|text| !text.is_empty())
                    .map(str::to_string);
                self.response = result
                    .get("response")
                    .and_then(Value::as_str)
                    .filter(|text| !text.trim().is_empty())
                    .map(str::to_string);
                if let Some(text) = &self.response {
                    events.push(ProviderEvent::Message {
                        text: text.chars().take(2_000).collect(),
                    });
                }
                for denied in result
                    .get("denied_actions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                {
                    let text = denied.to_string();
                    events.push(ProviderEvent::Error {
                        message: format!("action denied in headless mode: {text}"),
                    });
                    self.denied.push(text);
                }
                if let Some(usage) = result.get("usage") {
                    let get = |key: &str| usage.get(key).and_then(Value::as_u64);
                    let parsed = Usage {
                        input_tokens: get("input_tokens"),
                        output_tokens: get("output_tokens"),
                        cache_read_tokens: get("cache_read_tokens"),
                        cache_write_tokens: None,
                        cost_usd: None,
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
                let succeeded = self.status.as_deref() == Some("SUCCESS");
                if succeeded
                    && *code == Some(0)
                    && !self.denied.is_empty()
                    && self.response.is_none()
                {
                    Some(Failure {
                        kind: FailureKind::Permission,
                        message: format!(
                            "Antigravity stopped after headless mode denied {} action(s); allow the commands the task needs in Antigravity's settings or change providers.antigravity.permission_mode",
                            self.denied.len()
                        ),
                        retry_at: None,
                    })
                } else if succeeded && *code == Some(0) {
                    None
                } else {
                    let context = format!(
                        "{}\n{}",
                        self.error.clone().unwrap_or_default(),
                        output.stderr
                    );
                    Some(
                        classify_text(&context, now).unwrap_or(Failure {
                            kind: if self.status.is_some() {
                                FailureKind::Execution
                            } else {
                                FailureKind::Crash
                            },
                            message: self
                                .error
                                .clone()
                                .unwrap_or_else(|| {
                                    format!(
                                        "Antigravity exited with {} before reporting a result: {}",
                                        code.map(|c| c.to_string())
                                            .unwrap_or_else(|| "a signal".into()),
                                        agent_runner_process::first_line(&output.stderr)
                                    )
                                })
                                .chars()
                                .take(400)
                                .collect(),
                            retry_at: None,
                        }),
                    )
                }
            }
        };
        ExecutionOutcome {
            succeeded: failure.is_none(),
            final_message: self.response,
            native_session_id: self.conversation_id,
            model: None,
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
    use std::path::PathBuf;
    use std::time::Duration;

    fn run(fixture: &str, code: i32, stderr: &str) -> ExecutionOutcome {
        let mut parser: Box<dyn EventParser> = Box::new(AntigravityParser::default());
        for line in fixture.lines() {
            parser.on_line(line);
        }
        parser.finish(&CapturedOutput {
            termination: Termination::Exited(Some(code)),
            stdout: String::new(),
            stderr: stderr.into(),
            duration: Duration::from_millis(5),
        })
    }

    #[test]
    fn parses_a_successful_session() {
        let outcome = run(
            include_str!("../tests/fixtures/antigravity-success.jsonl"),
            0,
            "",
        );
        assert!(outcome.succeeded, "{:?}", outcome.failure);
        assert_eq!(
            outcome.native_session_id.as_deref(),
            Some("dd518b97-cec3-4245-8e3b-e3502059356a")
        );
        assert_eq!(outcome.commands, vec!["git status --short".to_string()]);
        assert_eq!(outcome.usage.input_tokens, Some(13214));
        assert_eq!(outcome.usage.cache_read_tokens, Some(8906));
        assert!(
            outcome
                .final_message
                .is_some_and(|m| m.contains("git status --short"))
        );
    }

    #[test]
    fn records_file_writes_and_denied_actions() {
        let mut parser: Box<dyn EventParser> = Box::new(AntigravityParser::default());
        let mut denied = 0;
        for line in include_str!("../tests/fixtures/antigravity-denied.jsonl").lines() {
            denied += parser
                .on_line(line)
                .iter()
                .filter(
                    |e| matches!(e, ProviderEvent::Error { message } if message.contains("denied")),
                )
                .count();
        }
        let outcome = parser.finish(&CapturedOutput {
            termination: Termination::Exited(Some(0)),
            stdout: String::new(),
            stderr: String::new(),
            duration: Duration::from_millis(5),
        });
        assert_eq!(outcome.files_touched, vec![r"C:\work\done.txt".to_string()]);
        assert_eq!(denied, 1);
        assert!(outcome.final_message.is_none());
        let failure = outcome
            .failure
            .expect("a session stopped by denied actions is not a success");
        assert_eq!(failure.kind, FailureKind::Permission);
    }

    #[test]
    fn reports_errors_from_the_result() {
        let outcome = run(
            include_str!("../tests/fixtures/antigravity-error.jsonl"),
            1,
            "error: stream input message is missing the \"event\" field",
        );
        let failure = outcome.failure.expect("failure");
        assert_eq!(failure.kind, FailureKind::Execution);
        assert!(failure.message.contains("missing the \"event\" field"));
    }

    #[test]
    fn invocation_allows_only_the_verification_commands() {
        let request = ExecutionRequest {
            cwd: PathBuf::from("/work"),
            prompt: "do it".into(),
            model: None,
            resume_session: None,
            timeout: Duration::from_secs(60),
            prompt_file: None,
            allowed_commands: vec!["cargo test".into()],
            read_only: false,
        };
        let invocation = Antigravity.invocation(&request, &ProviderConfig::default());
        let args = invocation.args;
        assert_eq!(&args[..2], ["--output-format", "stream-json"]);
        assert!(
            !args.contains(&"--mode".to_string()),
            "Antigravity's own permission settings apply by default"
        );
        let settings = &args[args
            .iter()
            .position(|a| a == "--settings")
            .expect("settings")
            + 1];
        assert_eq!(
            settings,
            r#"{"permissions":{"allow":["command(cargo test)"]}}"#
        );
        assert_eq!(&args[args.len() - 2..], ["-p", "do it"]);
        assert!(invocation.stdin.is_none());

        let long = ExecutionRequest {
            prompt: "x".repeat(MAX_INLINE_PROMPT + 1),
            prompt_file: Some(PathBuf::from("/data/sessions/run/TAR-1.prompt.md")),
            read_only: true,
            ..request
        };
        let args = Antigravity
            .invocation(&long, &ProviderConfig::default())
            .args;
        assert_eq!(&args[2..4], ["--mode", "plan"]);
        assert!(args.contains(&"--add-dir".to_string()));
        let without_file = ExecutionRequest {
            prompt: "y".repeat(MAX_INLINE_PROMPT + 10),
            prompt_file: None,
            read_only: true,
            cwd: PathBuf::from("/work"),
            model: None,
            resume_session: None,
            timeout: Duration::from_secs(60),
            allowed_commands: Vec::new(),
        };
        let spill_args = Antigravity
            .invocation(&without_file, &ProviderConfig::default())
            .args;
        let instruction = spill_args.last().expect("prompt");
        assert!(
            instruction.len() < 400,
            "a long planning prompt is not passed inline"
        );
        let spilled = instruction
            .split_whitespace()
            .find(|word| word.contains("agent-runner-prompt-"))
            .map(|word| word.trim_end_matches('.'))
            .expect("spill file");
        assert_eq!(
            std::fs::read_to_string(spilled).expect("read").len(),
            MAX_INLINE_PROMPT + 10
        );
        let _ = std::fs::remove_file(spilled);
        assert!(
            args.last()
                .is_some_and(|p| p.contains("TAR-1.prompt.md") && p.len() < 400)
        );
    }
}
