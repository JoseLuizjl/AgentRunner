mod adapter;
mod antigravity;
mod classify;
mod claude;
pub mod codex;
mod command;
pub mod instructions;
mod types;

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_runner_config::{AppConfig, ProviderConfig};
use agent_runner_core::text::redact_secrets;
use agent_runner_process::{
    CancelFlag, ProcessSpec, find_executable, first_line, line_sink, run, run_streaming,
};
use thiserror::Error;

pub use adapter::{Adapter, EventParser};
pub use classify::{classify_text, parse_reset_time};
pub use types::{
    Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, Invocation,
    ProbeReport, ProviderEvent, SupportLevel,
};

pub const BUILT_IN: &[&str] = &["claude", "codex", "antigravity"];

pub const NOT_YET_VALIDATED: &[(&str, &str)] = &[
    ("gemini", "Gemini CLI"),
    ("opencode", "OpenCode"),
    ("aider", "Aider"),
    ("cursor-agent", "Cursor CLI"),
    ("grok", "Grok CLI"),
];

#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("unknown provider '{name}'; built-in providers are {}, or define [providers.{name}] with kind = \"command\" in config.toml", BUILT_IN.join(", "))]
    Unknown { name: String },
    #[error("provider '{0}' is disabled in config.toml")]
    Disabled(String),
    #[error("{display} is not installed or '{program}' is not on PATH")]
    NotInstalled { display: String, program: String },
}

pub trait AgentExecutor: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn capabilities(&self) -> Capabilities;
    fn execute(
        &self,
        request: &ExecutionRequest,
        log_path: Option<&Path>,
        cancel: &CancelFlag,
        on_event: &mut dyn FnMut(&ProviderEvent),
        on_tick: &mut dyn FnMut(),
    ) -> ExecutionOutcome;
}

pub struct CliAgent {
    adapter: Box<dyn Adapter>,
    program: PathBuf,
    config: ProviderConfig,
}

fn adapter_for(name: &str, config: &ProviderConfig) -> Result<Box<dyn Adapter>, ProviderError> {
    match (name, config.kind.as_deref()) {
        (_, Some("command")) => Ok(Box::new(command::CommandAgent {
            name: name.to_string(),
            program: config.command.clone().unwrap_or_else(|| name.to_string()),
        })),
        ("claude", _) | (_, Some("claude")) => Ok(Box::new(claude::ClaudeCode)),
        ("codex", _) | (_, Some("codex")) => Ok(Box::new(codex::Codex::from_environment())),
        ("antigravity" | "agy", _) | (_, Some("antigravity")) => {
            Ok(Box::new(antigravity::Antigravity))
        }
        _ => Err(ProviderError::Unknown {
            name: name.to_string(),
        }),
    }
}

/// The adapter a configured provider name runs with (`agy` is Antigravity, and a provider can
/// name its kind), which decides how it loads instruction files.
pub fn adapter_id(name: &str, config: &AppConfig) -> Option<String> {
    adapter_for(name, &config.provider(name))
        .ok()
        .map(|adapter| adapter.id().to_string())
}

pub fn resolve(name: &str, config: &AppConfig) -> Result<CliAgent, ProviderError> {
    let provider_config = config.provider(name);
    if provider_config.enabled == Some(false) {
        return Err(ProviderError::Disabled(name.to_string()));
    }
    let adapter = adapter_for(name, &provider_config)?;
    let program_name = provider_config
        .command
        .clone()
        .unwrap_or_else(|| adapter.default_program().to_string());
    let program = find_executable(&program_name).ok_or_else(|| ProviderError::NotInstalled {
        display: adapter.display_name().to_string(),
        program: program_name.clone(),
    })?;
    Ok(CliAgent {
        adapter,
        program,
        config: provider_config,
    })
}

pub fn provider_names(config: &AppConfig) -> Vec<String> {
    let mut names: Vec<String> = BUILT_IN.iter().map(|name| name.to_string()).collect();
    for name in config.providers.keys() {
        if !names.contains(name) {
            names.push(name.clone());
        }
    }
    names
}

pub fn probe(name: &str, config: &AppConfig) -> Result<ProbeReport, ProviderError> {
    let provider_config = config.provider(name);
    let adapter = adapter_for(name, &provider_config)?;
    let support = if provider_config.kind.as_deref() == Some("command") {
        SupportLevel::Custom
    } else {
        SupportLevel::Supported
    };
    let program_name = provider_config
        .command
        .clone()
        .unwrap_or_else(|| adapter.default_program().to_string());
    let program = find_executable(&program_name);
    let mut report = ProbeReport {
        id: name.to_string(),
        display_name: adapter.display_name().to_string(),
        installed: program.is_some(),
        program: program
            .as_ref()
            .map(|path| path.to_string_lossy().to_string()),
        version: None,
        authenticated: None,
        auth_detail: None,
        capabilities: adapter.capabilities(),
        support,
    };
    let Some(program) = program else {
        return Ok(report);
    };
    if support == SupportLevel::Supported {
        report.version = run(&ProcessSpec::new(&program)
            .args(["--version"])
            .timeout(Duration::from_secs(20)))
        .ok()
        .map(|output| first_line(&output.combined()))
        .filter(|line| !line.is_empty());
    }
    if let Some(args) = adapter.auth_status_args()
        && let Ok(output) = run(&ProcessSpec::new(&program)
            .args(args)
            .timeout(Duration::from_secs(20)))
    {
        let (authenticated, detail) = adapter.interpret_auth_status(&output);
        report.authenticated = authenticated;
        report.auth_detail = detail;
    }
    Ok(report)
}

impl AgentExecutor for CliAgent {
    fn id(&self) -> &str {
        self.adapter.id()
    }

    fn display_name(&self) -> &str {
        self.adapter.display_name()
    }

    fn capabilities(&self) -> Capabilities {
        self.adapter.capabilities()
    }

    fn execute(
        &self,
        request: &ExecutionRequest,
        log_path: Option<&Path>,
        cancel: &CancelFlag,
        on_event: &mut dyn FnMut(&ProviderEvent),
        on_tick: &mut dyn FnMut(),
    ) -> ExecutionOutcome {
        let invocation = self.adapter.invocation(request, &self.config);
        let mut spec = ProcessSpec::new(&self.program)
            .args(invocation.args)
            .cwd(&request.cwd)
            .env("AGENT_RUNNER_SESSION", "1")
            .timeout(request.timeout);
        for (key, value) in invocation.env {
            spec = spec.env(key, value);
        }
        if let Some(stdin) = invocation.stdin {
            spec = spec.stdin(stdin);
        }
        let parser: Arc<Mutex<Option<Box<dyn EventParser>>>> =
            Arc::new(Mutex::new(Some(self.adapter.parser())));
        let pending: Arc<Mutex<Vec<ProviderEvent>>> = Arc::new(Mutex::new(Vec::new()));
        let mut log = log_path.and_then(|path| {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            File::create(path).ok().map(BufWriter::new)
        });
        let log_lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = {
            let parser = parser.clone();
            let pending = pending.clone();
            let log_lines = log_lines.clone();
            line_sink(move |kind, line| {
                if let Ok(mut lines) = log_lines.lock() {
                    let prefix = if kind == agent_runner_process::StreamKind::Stderr {
                        "[stderr] "
                    } else {
                        ""
                    };
                    lines.push(format!("{prefix}{}", redact_secrets(line)));
                }
                if kind == agent_runner_process::StreamKind::Stdout
                    && let Ok(mut guard) = parser.lock()
                    && let Some(parser) = guard.as_mut()
                {
                    let events = parser.on_line(line);
                    if !events.is_empty()
                        && let Ok(mut queue) = pending.lock()
                    {
                        queue.extend(events);
                    }
                }
            })
        };
        let mut flush = |log: &mut Option<BufWriter<File>>| {
            let events: Vec<ProviderEvent> = pending
                .lock()
                .map(|mut queue| queue.drain(..).collect())
                .unwrap_or_default();
            for event in &events {
                on_event(event);
            }
            if let Some(writer) = log.as_mut() {
                let lines: Vec<String> = log_lines
                    .lock()
                    .map(|mut lines| lines.drain(..).collect())
                    .unwrap_or_default();
                for line in lines {
                    let _ = writeln!(writer, "{line}");
                }
                let _ = writer.flush();
            }
        };
        let result = run_streaming(&spec, Some(sink), cancel, || {
            flush(&mut log);
            on_tick();
        });
        flush(&mut log);
        let parser = parser.lock().ok().and_then(|mut guard| guard.take());
        match (result, parser) {
            (Ok(output), Some(parser)) => parser.finish(&output),
            (Err(error), _) => ExecutionOutcome {
                failure: Some(Failure {
                    kind: match error {
                        agent_runner_process::ProcessError::NotFound(_) => {
                            FailureKind::NotInstalled
                        }
                        _ => FailureKind::Crash,
                    },
                    message: error.to_string(),
                    retry_at: None,
                }),
                ..ExecutionOutcome::default()
            },
            (Ok(_), None) => ExecutionOutcome {
                failure: Some(Failure {
                    kind: FailureKind::Crash,
                    message: "event parser was lost".into(),
                    retry_at: None,
                }),
                ..ExecutionOutcome::default()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_and_disabled_providers_are_rejected() {
        let mut config = AppConfig::default();
        assert!(matches!(
            resolve("nope", &config),
            Err(ProviderError::Unknown { .. })
        ));
        config.providers.insert(
            "claude".into(),
            ProviderConfig {
                enabled: Some(false),
                ..ProviderConfig::default()
            },
        );
        assert!(matches!(
            resolve("claude", &config),
            Err(ProviderError::Disabled(_))
        ));
    }

    #[test]
    fn custom_command_provider_runs_and_logs_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (program, args) = if cfg!(windows) {
            (
                "cmd",
                vec![
                    "/C".to_string(),
                    "echo working && echo token=ghp_abcdefghijklmnopqrstuvwxyz012345".to_string(),
                ],
            )
        } else {
            (
                "sh",
                vec![
                    "-c".to_string(),
                    "echo working && echo token=ghp_abcdefghijklmnopqrstuvwxyz012345".to_string(),
                ],
            )
        };
        let mut config = AppConfig::default();
        config.providers.insert(
            "local".into(),
            ProviderConfig {
                kind: Some("command".into()),
                command: Some(program.into()),
                args,
                ..ProviderConfig::default()
            },
        );
        let agent = resolve("local", &config).expect("resolve");
        let log = dir.path().join("session.log");
        let request = ExecutionRequest {
            cwd: dir.path().to_path_buf(),
            prompt: "hello".into(),
            model: None,
            resume_session: None,
            timeout: Duration::from_secs(30),
            prompt_file: None,
            allowed_commands: Vec::new(),
            read_only: false,
        };
        let outcome = agent.execute(
            &request,
            Some(&log),
            &CancelFlag::new(),
            &mut |_| {},
            &mut || {},
        );
        assert!(outcome.succeeded, "{:?}", outcome.failure);
        assert!(
            outcome
                .final_message
                .as_deref()
                .is_some_and(|text| text.contains("working"))
        );
        let logged = std::fs::read_to_string(&log).expect("log");
        assert!(logged.contains("working"));
        assert!(!logged.contains("ghp_abcdefghij"));
    }
}
