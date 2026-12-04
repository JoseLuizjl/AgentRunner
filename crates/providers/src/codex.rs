use agent_runner_config::ProviderConfig;
use agent_runner_core::{Usage, UsageSource};
use agent_runner_process::{CapturedOutput, Termination};
use chrono::Utc;
use serde_json::Value;

use crate::adapter::{Adapter, EventParser};
use crate::classify::classify_text;
use crate::types::{
    Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, Invocation,
    ProviderEvent,
};

#[derive(Default)]
pub struct Codex {
    agent_runner_server: Option<String>,
}

impl Codex {
    /// Reads the user's Codex configuration once, when the adapter is created.
    pub fn from_environment() -> Codex {
        Codex {
            agent_runner_server: codex_config_text().and_then(|text| agent_runner_server(&text)),
        }
    }
}

pub(crate) fn codex_config_text() -> Option<String> {
    let home = std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| directories::BaseDirs::new().map(|dirs| dirs.home_dir().join(".codex")))?;
    std::fs::read_to_string(home.join("config.toml")).ok()
}

/// Name of the user's MCP server entry that runs `agent-runner mcp serve`, if any.
pub fn agent_runner_server(config_text: &str) -> Option<String> {
    let config: toml::Table = config_text.parse().ok()?;
    let servers = config.get("mcp_servers")?.as_table()?;
    servers.iter().find_map(|(name, server)| {
        let server = server.as_table()?;
        if server.get("enabled").and_then(toml::Value::as_bool) == Some(false) {
            return None;
        }
        let command = server.get("command")?.as_str()?.to_ascii_lowercase();
        let args: Vec<&str> = server
            .get("args")
            .and_then(toml::Value::as_array)
            .map(|args| args.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default();
        let runs_agent_runner = command.contains("agent-runner");
        (runs_agent_runner && args.first() == Some(&"mcp")).then(|| name.clone())
    })
}

/// `codex exec` refuses MCP calls that would need approval, and Agent Runner's own tools all
/// need it by default. Approving them for the session only leaves the user's config untouched.
/// Facts about the user's Codex sandbox that explain failures inside agent sessions. Commands
/// that work in the user's own terminal can fail there, and Agent Runner can't change that.
pub fn sandbox_notes(config_text: &str) -> Vec<String> {
    let Ok(config) = config_text.parse::<toml::Table>() else {
        return Vec::new();
    };
    let mut notes = Vec::new();
    let windows_sandbox = config
        .get("windows")
        .and_then(|windows| windows.get("sandbox"))
        .and_then(toml::Value::as_str);
    if windows_sandbox == Some("elevated") {
        notes.push("[windows] sandbox = \"elevated\" runs commands as separate sandbox accounts, so they can't use your Windows Credential Manager (OS error 1312) or credentials stored there, such as the GitHub CLI's".to_string());
    }
    let network = config
        .get("sandbox_workspace_write")
        .and_then(|section| section.get("network_access"))
        .and_then(toml::Value::as_bool)
        .unwrap_or(false);
    if !network {
        notes.push("commands in the workspace-write sandbox have no network access (sandbox_workspace_write.network_access is not true), so gh, package installs and web requests fail inside sessions".to_string());
    }
    notes
}

/// The sandbox notes for the current user's Codex configuration.
pub fn environment_notes() -> Vec<String> {
    codex_config_text()
        .map(|text| sandbox_notes(&text))
        .unwrap_or_default()
}

/// Codex reads the key path of a `-c` override literally, so a quoted server name doesn't match
/// the configured entry and makes the configuration invalid. Only bare TOML keys are used.
pub fn mcp_approval_override(server: &str) -> Option<String> {
    server
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        .then(|| format!("mcp_servers.{server}.default_tools_approval_mode=\"approve\""))
}

impl Adapter for Codex {
    fn id(&self) -> &str {
        "codex"
    }

    fn display_name(&self) -> &str {
        "OpenAI Codex"
    }

    fn default_program(&self) -> &str {
        "codex"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            headless: true,
            streaming_events: true,
            session_resume: true,
            structured_final_output: true,
            usage_reporting: true,
            rate_limit_events: false,
            cost_reporting: false,
            sandboxing: true,
            permission_modes: true,
            cancellation: true,
            mcp: true,
            hooks: false,
            auth_status: true,
        }
    }

    fn invocation(&self, request: &ExecutionRequest, config: &ProviderConfig) -> Invocation {
        let mut args: Vec<String> = vec![
            "exec".into(),
            "--sandbox".into(),
            if request.read_only {
                "read-only".to_string()
            } else {
                config
                    .sandbox
                    .clone()
                    .unwrap_or_else(|| "workspace-write".into())
            },
            "--cd".into(),
            request.cwd.to_string_lossy().to_string(),
        ];
        if let Some(session) = &request.resume_session {
            args.push("resume".into());
            args.push(session.clone());
        }
        args.extend(["--json".into(), "--skip-git-repo-check".into()]);
        if let Some(setting) = self
            .agent_runner_server
            .as_deref()
            .and_then(mcp_approval_override)
        {
            args.extend(["-c".into(), setting]);
        }
        if let Some(model) = request.model.as_ref().or(config.model.as_ref()) {
            args.push("--model".into());
            args.push(model.clone());
        }
        args.extend(config.extra_args.iter().cloned());
        args.push("-".into());
        Invocation {
            args,
            stdin: Some(request.prompt.clone()),
            env: Vec::new(),
        }
    }

    fn parser(&self) -> Box<dyn EventParser> {
        Box::new(CodexParser::default())
    }

    fn auth_status_args(&self) -> Option<Vec<String>> {
        Some(vec!["login".into(), "status".into()])
    }

    fn interpret_auth_status(&self, output: &CapturedOutput) -> (Option<bool>, Option<String>) {
        let text = output.combined();
        let detail = agent_runner_process::first_line(&text);
        let logged_in = output.success() && !text.to_ascii_lowercase().contains("not logged in");
        (Some(logged_in), (!detail.is_empty()).then_some(detail))
    }
}

#[derive(Default)]
pub struct CodexParser {
    thread_id: Option<String>,
    last_message: Option<String>,
    usage: Option<Usage>,
    errors: Vec<String>,
    turn_failed: Option<String>,
    turn_completed: bool,
    commands: Vec<String>,
    files: Vec<String>,
}

impl EventParser for CodexParser {
    fn on_line(&mut self, line: &str) -> Vec<ProviderEvent> {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        let mut events = Vec::new();
        match event.get("type").and_then(Value::as_str) {
            Some("thread.started") => {
                if let Some(id) = event.get("thread_id").and_then(Value::as_str) {
                    self.thread_id = Some(id.to_string());
                    events.push(ProviderEvent::SessionStarted {
                        native_session_id: id.to_string(),
                        model: None,
                    });
                }
            }
            Some("item.completed") => {
                let item = event.get("item").cloned().unwrap_or(Value::Null);
                match item.get("type").and_then(Value::as_str) {
                    Some("agent_message") => {
                        if let Some(text) = item.get("text").and_then(Value::as_str) {
                            self.last_message = Some(text.to_string());
                            events.push(ProviderEvent::Message {
                                text: text.chars().take(2_000).collect(),
                            });
                        }
                    }
                    Some("command_execution") => {
                        let command = item
                            .get("command")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string();
                        let exit_code = item
                            .get("exit_code")
                            .and_then(Value::as_i64)
                            .map(|code| code as i32);
                        let output = item
                            .get("aggregated_output")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        self.commands.push(command.clone());
                        events.push(ProviderEvent::CommandExecuted {
                            command,
                            exit_code,
                            output,
                        });
                    }
                    Some("file_change") => {
                        for change in item
                            .get("changes")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default()
                        {
                            if let Some(path) = change.get("path").and_then(Value::as_str) {
                                if !self.files.iter().any(|known| known == path) {
                                    self.files.push(path.to_string());
                                }
                                events.push(ProviderEvent::FileChanged {
                                    path: path.to_string(),
                                });
                            }
                        }
                    }
                    Some("mcp_tool_call") => {
                        let tool = item
                            .get("tool")
                            .and_then(Value::as_str)
                            .unwrap_or("mcp")
                            .to_string();
                        events.push(ProviderEvent::ToolUse {
                            tool,
                            detail: String::new(),
                        });
                    }
                    Some("error") => {
                        if let Some(message) = item.get("message").and_then(Value::as_str) {
                            events.push(ProviderEvent::Error {
                                message: message.to_string(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Some("turn.completed") => {
                self.turn_completed = true;
                if let Some(usage) = event.get("usage") {
                    let get = |key: &str| usage.get(key).and_then(Value::as_u64);
                    let cached = get("cached_input_tokens");
                    let parsed = Usage {
                        input_tokens: get("input_tokens")
                            .map(|input| input.saturating_sub(cached.unwrap_or(0))),
                        output_tokens: get("output_tokens"),
                        cache_read_tokens: cached,
                        cache_write_tokens: get("cache_write_input_tokens"),
                        cost_usd: None,
                        source: UsageSource::ProviderReported,
                    };
                    events.push(ProviderEvent::Usage {
                        usage: parsed.clone(),
                    });
                    self.usage = Some(parsed);
                }
            }
            Some("turn.failed") => {
                let message = event
                    .pointer("/error/message")
                    .and_then(Value::as_str)
                    .unwrap_or("turn failed")
                    .to_string();
                self.turn_failed = Some(message.clone());
                events.push(ProviderEvent::Error { message });
            }
            Some("error") => {
                let message = event
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error")
                    .to_string();
                self.errors.push(message.clone());
                events.push(ProviderEvent::Error { message });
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
                if let Some(message) = &self.turn_failed {
                    let context = format!("{message}\n{}", self.errors.join("\n"));
                    Some(classify_text(&context, now).unwrap_or(Failure {
                        kind: FailureKind::Execution,
                        message: message.chars().take(400).collect(),
                        retry_at: None,
                    }))
                } else if *code != Some(0) || !self.turn_completed {
                    let context = format!(
                        "{}\n{}\n{}",
                        self.errors.join("\n"),
                        output.stderr,
                        output
                            .stdout
                            .lines()
                            .rev()
                            .take(5)
                            .collect::<Vec<_>>()
                            .join("\n")
                    );
                    Some(classify_text(&context, now).unwrap_or(Failure {
                        kind: FailureKind::Crash,
                        message: format!(
                            "Codex exited with {} before completing its turn: {}",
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
            final_message: self.last_message,
            native_session_id: self.thread_id,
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

    #[test]
    fn finds_the_agent_runner_mcp_server_in_codex_config() {
        let config = r#"
model = "x"
[mcp_servers.node_repl]
command = "node_repl.exe"

[mcp_servers.agent-runner]
command = 'C:\Users\me\.cargo\bin\agent-runner.exe'
args = ["mcp", "serve"]
"#;
        assert_eq!(agent_runner_server(config).as_deref(), Some("agent-runner"));
        assert_eq!(
            mcp_approval_override("agent-runner").as_deref(),
            Some(r#"mcp_servers.agent-runner.default_tools_approval_mode="approve""#)
        );
        assert_eq!(mcp_approval_override("agent.runner"), None);
        let disabled = config.replace(
            "args = [\"mcp\", \"serve\"]",
            "args = [\"mcp\", \"serve\"]\nenabled = false",
        );
        assert_eq!(agent_runner_server(&disabled), None);
        let codex = Codex {
            agent_runner_server: Some("agent-runner".into()),
        };
        let request = ExecutionRequest {
            cwd: std::path::PathBuf::from("."),
            prompt: "x".into(),
            model: None,
            resume_session: None,
            timeout: std::time::Duration::from_secs(1),
            prompt_file: None,
            allowed_commands: vec![],
            read_only: false,
        };
        let args = codex.invocation(&request, &ProviderConfig::default()).args;
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1].contains("agent-runner"))
        );
        let args = Codex::default()
            .invocation(&request, &ProviderConfig::default())
            .args;
        assert!(!args.iter().any(|arg| arg == "-c"));
        assert_eq!(
            agent_runner_server("[mcp_servers.other]\ncommand = \"node\""),
            None
        );
        assert_eq!(agent_runner_server("not toml ["), None);
        let notes = sandbox_notes("[windows]\nsandbox = \"elevated\"\n");
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert!(notes[0].contains("1312"));
        let open = sandbox_notes("[sandbox_workspace_write]\nnetwork_access = true\n");
        assert!(open.is_empty(), "{open:?}");
    }
    use std::time::Duration;

    fn run(fixture: &str, code: i32) -> ExecutionOutcome {
        let mut parser: Box<dyn EventParser> = Box::new(CodexParser::default());
        for line in fixture.lines() {
            parser.on_line(line);
        }
        parser.finish(&CapturedOutput {
            termination: Termination::Exited(Some(code)),
            stdout: String::new(),
            stderr: "Reading additional input from stdin...".into(),
            duration: Duration::from_millis(5),
        })
    }

    #[test]
    fn parses_successful_turn() {
        let outcome = run(include_str!("../tests/fixtures/codex-success.jsonl"), 0);
        assert!(outcome.succeeded);
        assert_eq!(
            outcome.native_session_id.as_deref(),
            Some("01a22ce0-8159-73d3-b292-65d2d1d0aeac")
        );
        assert_eq!(
            outcome.usage.input_tokens,
            Some(32059 - 15488),
            "cached input is reported separately, as for Claude Code"
        );
        assert_eq!(outcome.usage.cache_read_tokens, Some(15488));
        assert_eq!(outcome.files_touched, vec!["src/lib.rs".to_string()]);
        assert_eq!(outcome.commands, vec!["cargo test".to_string()]);
    }

    #[test]
    fn failed_turn_is_classified_with_retry_time() {
        let reset = (Utc::now() + chrono::Duration::hours(3))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let captured = include_str!("../tests/fixtures/codex-failure.jsonl")
            .replace("2026-12-01T09:00:00Z", &reset);
        let outcome = run(&captured, 1);
        let failure = outcome.failure.expect("failure");
        assert_eq!(failure.kind, FailureKind::UsageLimit);
        assert_eq!(
            failure
                .retry_at
                .map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string()),
            Some(reset)
        );
    }

    #[test]
    fn resume_uses_exec_resume_subcommand() {
        let request = ExecutionRequest {
            cwd: "/work".into(),
            prompt: "continue".into(),
            model: Some("gpt-x".into()),
            resume_session: Some("thread-1".into()),
            timeout: Duration::from_secs(60),
            prompt_file: None,
            allowed_commands: Vec::new(),
            read_only: false,
        };
        let invocation = Codex::default().invocation(&request, &ProviderConfig::default());
        let resume_at = invocation
            .args
            .iter()
            .position(|arg| arg == "resume")
            .expect("resume");
        assert_eq!(invocation.args[resume_at + 1], "thread-1");
        let sandbox_at = invocation
            .args
            .iter()
            .position(|arg| arg == "--sandbox")
            .expect("sandbox");
        assert!(sandbox_at < resume_at);
        assert_eq!(invocation.args.last().map(String::as_str), Some("-"));
        assert!(
            invocation
                .args
                .windows(2)
                .any(|pair| pair == ["--sandbox", "workspace-write"])
        );
    }
}
