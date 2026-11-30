use agent_runner_config::ProviderConfig;
use agent_runner_process::{CapturedOutput, Termination};
use chrono::Utc;

use crate::adapter::{Adapter, EventParser};
use crate::classify::classify_text;
use crate::types::{
    Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, Invocation,
    ProviderEvent,
};

pub struct CommandAgent {
    pub name: String,
    pub program: String,
}

impl Adapter for CommandAgent {
    fn id(&self) -> &str {
        &self.name
    }

    fn display_name(&self) -> &str {
        &self.name
    }

    fn default_program(&self) -> &str {
        &self.program
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            headless: true,
            streaming_events: false,
            session_resume: false,
            structured_final_output: false,
            usage_reporting: false,
            rate_limit_events: false,
            cost_reporting: false,
            sandboxing: false,
            permission_modes: false,
            cancellation: true,
            mcp: false,
            hooks: false,
            auth_status: false,
        }
    }

    fn invocation(&self, request: &ExecutionRequest, config: &ProviderConfig) -> Invocation {
        let prompt_file = request
            .prompt_file
            .as_ref()
            .map(|path| path.to_string_lossy().to_string())
            .unwrap_or_default();
        let cwd = request.cwd.to_string_lossy().to_string();
        let uses_prompt_placeholder = config
            .args
            .iter()
            .any(|arg| arg.contains("{prompt}") || arg.contains("{prompt_file}"));
        let args = config
            .args
            .iter()
            .map(|arg| {
                arg.replace("{prompt_file}", &prompt_file)
                    .replace("{cwd}", &cwd)
                    .replace("{prompt}", &request.prompt)
            })
            .chain(config.extra_args.iter().cloned())
            .collect();
        Invocation {
            args,
            stdin: (!uses_prompt_placeholder).then(|| request.prompt.clone()),
            env: vec![("AGENT_RUNNER_CWD".into(), cwd)],
        }
    }

    fn parser(&self) -> Box<dyn EventParser> {
        Box::new(PlainParser { lines: Vec::new() })
    }
}

pub struct PlainParser {
    lines: Vec<String>,
}

impl EventParser for PlainParser {
    fn on_line(&mut self, line: &str) -> Vec<ProviderEvent> {
        self.lines.push(line.to_string());
        if self.lines.len() > 400 {
            self.lines.drain(..200);
        }
        Vec::new()
    }

    fn finish(self: Box<Self>, output: &CapturedOutput) -> ExecutionOutcome {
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
            Termination::Exited(Some(0)) => None,
            Termination::Exited(code) => {
                let text = format!("{}\n{}", output.stderr, self.lines.join("\n"));
                Some(classify_text(&text, Utc::now()).unwrap_or(Failure {
                    kind: FailureKind::Execution,
                    message: format!(
                        "agent command exited with {}: {}",
                        code.map(|c| c.to_string()).unwrap_or_else(|| "a signal".into()),
                        agent_runner_process::first_line(&output.stderr)
                    ),
                    retry_at: None,
                }))
            }
        };
        let tail: Vec<String> = self.lines.iter().rev().take(80).rev().cloned().collect();
        ExecutionOutcome {
            succeeded: failure.is_none(),
            final_message: (!tail.is_empty()).then(|| tail.join("\n")),
            failure,
            duration_ms: output.duration.as_millis() as u64,
            exit_code: output.exit_code(),
            ..ExecutionOutcome::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn substitutes_placeholders_and_skips_stdin_when_prompt_is_inlined() {
        let agent = CommandAgent {
            name: "local".into(),
            program: "my-agent".into(),
        };
        let config = ProviderConfig {
            args: vec![
                "--message-file".into(),
                "{prompt_file}".into(),
                "--root={cwd}".into(),
            ],
            ..ProviderConfig::default()
        };
        let request = ExecutionRequest {
            cwd: "/work".into(),
            prompt: "fix".into(),
            model: None,
            resume_session: None,
            timeout: Duration::from_secs(5),
            prompt_file: Some("/tmp/p.md".into()),
            allowed_commands: Vec::new(),
            read_only: false,
        };
        let invocation = agent.invocation(&request, &config);
        assert_eq!(
            invocation.args,
            vec!["--message-file", "/tmp/p.md", "--root=/work"]
        );
        assert!(invocation.stdin.is_none());
        let plain = agent.invocation(&request, &ProviderConfig::default());
        assert_eq!(plain.stdin.as_deref(), Some("fix"));
    }
}
