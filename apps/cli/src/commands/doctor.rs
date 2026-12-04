use agent_runner_process::{ProcessSpec, find_executable, first_line, run as run_process};
use serde::Serialize;
use std::time::Duration;

use crate::app::App;
use crate::error::{CliError, CliResult};

#[derive(Debug, Serialize)]
struct Check {
    name: String,
    status: &'static str,
    detail: String,
}

impl Check {
    fn new(name: &str, status: &'static str, detail: impl Into<String>) -> Self {
        Check {
            name: name.to_string(),
            status,
            detail: detail.into(),
        }
    }
}

fn tool_version(program: &str, args: &[&str]) -> Option<String> {
    let path = find_executable(program)?;
    let output = run_process(
        &ProcessSpec::new(path)
            .args(args.iter().copied())
            .timeout(Duration::from_secs(15)),
    )
    .ok()?;
    let text = first_line(&output.combined());
    Some(if text.is_empty() {
        "installed".to_string()
    } else {
        text
    })
}

fn run_checks(app: &mut App) -> Vec<Check> {
    let mut checks = Vec::new();
    let data_dir = app.paths.data_dir.clone();
    match std::fs::create_dir_all(&data_dir) {
        Ok(()) => checks.push(Check::new(
            "data directory",
            "ok",
            data_dir.display().to_string(),
        )),
        Err(error) => checks.push(Check::new(
            "data directory",
            "error",
            format!("{}: {error}", data_dir.display()),
        )),
    }
    match app.store() {
        Ok(store) => match (store.integrity_check(), store.schema_version()) {
            (Ok(integrity), Ok(version)) if integrity == "ok" => checks.push(Check::new(
                "database",
                "ok",
                format!("schema v{version} at {}", app.paths.database().display()),
            )),
            (Ok(_), Err(error)) | (Err(error), _) => {
                checks.push(Check::new("database", "error", error.to_string()))
            }
            (Ok(integrity), Ok(_)) => checks.push(Check::new("database", "error", integrity)),
        },
        Err(error) => checks.push(Check::new("database", "error", error.message)),
    }
    let config_file = app.paths.config_file();
    checks.push(Check::new(
        "configuration",
        "ok",
        if config_file.exists() {
            let provider = app.config.default_provider.as_deref().unwrap_or("not set");
            format!(
                "{} (default provider: {provider}; {} provider overrides)",
                config_file.display(),
                app.config.providers.len()
            )
        } else {
            format!("using defaults ({} not present)", config_file.display())
        },
    ));
    match tool_version("git", &["--version"]) {
        Some(version) => checks.push(Check::new("git", "ok", version)),
        None => checks.push(Check::new(
            "git",
            "warn",
            "not found; repository features are unavailable",
        )),
    }
    match tool_version("gh", &["--version"]) {
        Some(version) => {
            let authenticated = find_executable("gh")
                .and_then(|gh| {
                    run_process(
                        &ProcessSpec::new(gh)
                            .args(["auth", "status"])
                            .timeout(Duration::from_secs(15)),
                    )
                    .ok()
                })
                .map(|output| output.success())
                .unwrap_or(false);
            if authenticated {
                checks.push(Check::new(
                    "github cli",
                    "ok",
                    format!("{version}; authenticated"),
                ));
            } else {
                checks.push(Check::new(
                    "github cli",
                    "warn",
                    format!("{version}; not authenticated (run `gh auth login`)"),
                ));
            }
        }
        None => checks.push(Check::new(
            "github cli",
            "warn",
            "not found; GitHub features are unavailable",
        )),
    }
    for (name, program) in [
        ("claude code", "claude"),
        ("codex", "codex"),
        ("antigravity", "agy"),
        ("gemini cli", "gemini"),
        ("opencode", "opencode"),
        ("aider", "aider"),
    ] {
        match tool_version(program, &["--version"]) {
            Some(version) => {
                checks.push(Check::new(name, "ok", version));
                if program == "codex" {
                    for note in agent_runner_providers::codex::environment_notes() {
                        checks.push(Check::new(
                            "codex sandbox",
                            "info",
                            format!("{note}; Agent Runner runs verification commands outside the sandbox"),
                        ));
                    }
                }
            }
            None => checks.push(Check::new(name, "info", "not installed")),
        }
    }
    checks
}

pub fn run(app: &mut App) -> CliResult {
    let checks = run_checks(app);
    let failed = checks.iter().any(|check| check.status == "error");
    app.out.emit(&checks, |style| {
        checks
            .iter()
            .map(|check| {
                let marker = match check.status {
                    "ok" => style.green("ok  "),
                    "warn" => style.yellow("warn"),
                    "error" => style.red("fail"),
                    _ => style.dim("--  "),
                };
                format!("{marker}  {:<16} {}", check.name, style.dim(&check.detail))
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    if failed {
        Err(CliError::failure("one or more required checks failed"))
    } else {
        Ok(())
    }
}
