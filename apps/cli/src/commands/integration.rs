use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_runner_process::{ProcessSpec, find_executable, run as run_process};
use serde::Serialize;
use serde_json::{Value, json};

use crate::app::App;
use crate::cli::IntegrationCommand;
use crate::error::{CliError, CliResult};

const SERVER_NAME: &str = "agent-runner";
const SKILL_MARKER: &str = "<!-- managed by agent-runner -->";
const HOOK_EVENTS: &[&str] = &["SessionStart", "SessionEnd"];

const SKILL: &str = r#"---
name: agent-runner
description: Use when working in a project tracked by Agent Runner - to find the next task, recall project memory and decisions, record progress, or complete a task with verification.
---
<!-- managed by agent-runner -->

# Agent Runner

This project may be tracked by Agent Runner, which keeps tasks, memory, checkpoints and verification evidence outside any single session.

- Start with the `context_handoff` tool (or `agent-runner context handoff`) to see progress, blockers and the next task.
- Use `task_next` / `agent-runner task next` instead of guessing what to do.
- Search before re-investigating: `memory_search` and `context_search`, then expand references with `context_get`.
- Record durable decisions and lessons with `memory_add`; record progress with `checkpoint_add`.
- Finish with `task_complete`: it runs the project's verification commands and only completes the task when they pass. Never claim completion without them.
- If you are blocked on a human decision or credentials, use `task_block` with the reason.

If Agent Runner is not installed or the project is not registered, continue normally.
"#;

#[derive(Debug, Serialize)]
struct Step {
    description: String,
    #[serde(skip)]
    action: Action,
}

#[derive(Debug)]
enum Action {
    Command(Vec<String>),
    WriteFile(PathBuf, String),
    RemoveFile(PathBuf),
    WriteSettings(PathBuf, Value),
    Nothing,
}

fn claude_config_dir() -> CliResult<PathBuf> {
    if let Some(dir) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    std::env::home_dir()
        .map(|home| home.join(".claude"))
        .ok_or_else(|| CliError::failure("cannot determine the home directory"))
}

fn exe() -> CliResult<String> {
    Ok(std::env::current_exe()?.to_string_lossy().to_string())
}

fn hook_command(exe: &str) -> String {
    format!("\"{exe}\" hook claude")
}

fn is_our_command(hook: &Value) -> bool {
    hook.get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains("agent-runner") && c.ends_with("hook claude"))
}

fn is_our_hook(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hooks| hooks.iter().any(is_our_command))
}

fn strip_our_commands(list: &mut Vec<Value>) -> bool {
    let mut changed = false;
    for entry in list.iter_mut() {
        if let Some(hooks) = entry.get_mut("hooks").and_then(Value::as_array_mut) {
            let before = hooks.len();
            hooks.retain(|hook| !is_our_command(hook));
            changed |= hooks.len() != before;
        }
    }
    let before = list.len();
    list.retain(|entry| {
        entry
            .get("hooks")
            .and_then(Value::as_array)
            .is_none_or(|hooks| !hooks.is_empty())
    });
    changed || list.len() != before
}

pub fn add_hooks(settings: &Value, command: &str) -> (Value, bool) {
    let mut settings = if settings.is_object() {
        settings.clone()
    } else {
        json!({})
    };
    let mut changed = false;
    let hooks = settings
        .as_object_mut()
        .map(|object| object.entry("hooks").or_insert_with(|| json!({})));
    let Some(hooks) = hooks.and_then(Value::as_object_mut) else {
        return (settings, false);
    };
    for event in HOOK_EVENTS {
        let entries = hooks.entry(event.to_string()).or_insert_with(|| json!([]));
        if let Some(list) = entries.as_array_mut()
            && !list.iter().any(is_our_hook)
        {
            list.push(
                json!({ "hooks": [{ "type": "command", "command": command, "timeout": 30 }] }),
            );
            changed = true;
        }
    }
    (settings, changed)
}

pub fn remove_hooks(settings: &Value) -> (Value, bool) {
    let mut settings = settings.clone();
    let mut changed = false;
    if let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) {
        for event in HOOK_EVENTS {
            if let Some(list) = hooks.get_mut(*event).and_then(Value::as_array_mut) {
                changed |= strip_our_commands(list);
            }
        }
        hooks.retain(|_, value| value.as_array().is_none_or(|list| !list.is_empty()));
        if hooks.is_empty()
            && let Some(object) = settings.as_object_mut()
        {
            object.remove("hooks");
        }
    }
    (settings, changed)
}

fn read_settings(path: &Path) -> CliResult<Value> {
    match std::fs::read_to_string(path) {
        Ok(text) if text.trim().is_empty() => Ok(json!({})),
        Ok(text) => serde_json::from_str(&text).map_err(|error| {
            CliError::invalid(format!(
                "{} is not valid JSON ({error}); fix it before installing hooks",
                path.display()
            ))
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(error) => Err(error.into()),
    }
}

fn command_succeeds(program: &str, args: &[&str]) -> Option<bool> {
    let path = find_executable(program)?;
    run_process(
        &ProcessSpec::new(path)
            .args(args.iter().copied())
            .timeout(Duration::from_secs(30)),
    )
    .ok()
    .map(|output| output.success())
}

fn mcp_registered(provider: &str) -> Option<bool> {
    command_succeeds(provider, &["mcp", "get", SERVER_NAME])
}

fn plan_for(provider: &str, install: bool, with_hooks: bool) -> CliResult<Vec<Step>> {
    let exe = exe()?;
    let mut steps = Vec::new();
    match provider {
        "claude" | "codex" => {}
        other => {
            return Err(CliError::invalid(format!(
                "no integration for '{other}'; supported: claude, codex"
            )));
        }
    }
    if find_executable(provider).is_none() {
        return Err(CliError::unavailable(format!(
            "{provider} is not installed"
        )));
    }
    let registered = mcp_registered(provider).unwrap_or(false);
    match (install, registered) {
        (true, false) => {
            let mut command = vec![provider.to_string(), "mcp".into(), "add".into()];
            if provider == "claude" {
                command.extend(["--scope".into(), "user".into()]);
            }
            command.extend([
                SERVER_NAME.into(),
                "--".into(),
                exe.clone(),
                "mcp".into(),
                "serve".into(),
            ]);
            steps.push(Step {
                description: format!("register the MCP server: {}", command.join(" ")),
                action: Action::Command(command),
            });
        }
        (false, true) => {
            let mut command = vec![provider.to_string(), "mcp".into(), "remove".into()];
            if provider == "claude" {
                command.extend(["--scope".into(), "user".into()]);
            }
            command.push(SERVER_NAME.into());
            steps.push(Step {
                description: format!("unregister the MCP server: {}", command.join(" ")),
                action: Action::Command(command),
            });
        }
        (true, true) => steps.push(Step {
            description: "MCP server already registered".into(),
            action: Action::Nothing,
        }),
        (false, false) => {}
    }
    if provider == "claude" {
        let config = claude_config_dir()?;
        let skill = config.join("skills").join(SERVER_NAME).join("SKILL.md");
        let existing = std::fs::read_to_string(&skill).ok();
        match (install, existing.as_deref()) {
            (true, None) => steps.push(Step {
                description: format!("write skill {}", skill.display()),
                action: Action::WriteFile(skill, SKILL.to_string()),
            }),
            (true, Some(text)) if !text.contains(SKILL_MARKER) => steps.push(Step {
                description: format!("keep {} (not created by agent-runner)", skill.display()),
                action: Action::Nothing,
            }),
            (true, Some(_)) => steps.push(Step {
                description: format!("refresh skill {}", skill.display()),
                action: Action::WriteFile(skill, SKILL.to_string()),
            }),
            (false, Some(text)) if text.contains(SKILL_MARKER) => steps.push(Step {
                description: format!("remove skill {}", skill.display()),
                action: Action::RemoveFile(skill),
            }),
            _ => {}
        }
        let settings_path = config.join("settings.json");
        let settings = read_settings(&settings_path)?;
        let (updated, changed) = if install {
            if with_hooks {
                add_hooks(&settings, &hook_command(&exe))
            } else {
                (settings, false)
            }
        } else {
            remove_hooks(&settings)
        };
        if changed {
            let verb = if install {
                "add SessionStart/SessionEnd hooks to"
            } else {
                "remove agent-runner hooks from"
            };
            steps.push(Step {
                description: format!(
                    "{verb} {} (a backup is written first)",
                    settings_path.display()
                ),
                action: Action::WriteSettings(settings_path, updated),
            });
        }
    }
    Ok(steps)
}

fn apply(steps: &[Step]) -> CliResult {
    for step in steps {
        match &step.action {
            Action::Command(argv) => {
                let (program, args) = argv
                    .split_first()
                    .ok_or_else(|| CliError::failure("empty command"))?;
                let path = find_executable(program)
                    .ok_or_else(|| CliError::unavailable(format!("{program} is not installed")))?;
                let output = run_process(
                    &ProcessSpec::new(path)
                        .args(args.iter().cloned())
                        .timeout(Duration::from_secs(60)),
                )?;
                if !output.success() {
                    return Err(CliError::failure(format!(
                        "`{}` failed: {}",
                        argv.join(" "),
                        output.combined().trim()
                    )));
                }
            }
            Action::WriteFile(path, contents) => {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, contents)?;
            }
            Action::RemoveFile(path) => {
                std::fs::remove_file(path)?;
                if let Some(parent) = path.parent() {
                    let _ = std::fs::remove_dir(parent);
                }
            }
            Action::WriteSettings(path, value) => {
                if path.exists() {
                    std::fs::copy(path, path.with_extension("json.agent-runner.bak"))?;
                } else if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(
                    path,
                    serde_json::to_string_pretty(value).unwrap_or_default() + "\n",
                )?;
            }
            Action::Nothing => {}
        }
    }
    Ok(())
}

pub fn run(app: &mut App, command: IntegrationCommand) -> CliResult {
    let install = matches!(&command, IntegrationCommand::Install { .. });
    match command {
        IntegrationCommand::Install {
            provider,
            yes,
            no_hooks,
        }
        | IntegrationCommand::Uninstall {
            provider,
            yes,
            no_hooks,
        } if !yes => {
            let steps = plan_for(&provider, install, !no_hooks)?;
            app.out.emit(&json!({ "dry_run": true, "steps": steps }), |style| {
                let mut lines = vec![format!("{} for {provider}:", if install { "Install plan" } else { "Uninstall plan" })];
                if steps.is_empty() {
                    lines.push("  nothing to do".into());
                }
                lines.extend(steps.iter().map(|step| format!("  - {}", step.description)));
                lines.push(style.dim("Re-run with --yes to apply. Existing instructions and unrelated settings are preserved."));
                lines.join("\n")
            });
            Ok(())
        }
        IntegrationCommand::Install {
            provider, no_hooks, ..
        }
        | IntegrationCommand::Uninstall {
            provider, no_hooks, ..
        } => {
            let steps = plan_for(&provider, install, !no_hooks)?;
            apply(&steps)?;
            app.out
                .emit(&json!({ "applied": true, "steps": steps }), |style| {
                    let mut lines = vec![format!(
                        "{} {provider} integration",
                        style.green(if install { "Installed" } else { "Removed" })
                    )];
                    lines.extend(steps.iter().map(|step| format!("  - {}", step.description)));
                    lines.join("\n")
                });
            Ok(())
        }
        IntegrationCommand::List | IntegrationCommand::Doctor => {
            let config = claude_config_dir()?;
            let settings =
                read_settings(&config.join("settings.json")).unwrap_or_else(|_| json!({}));
            let hooks = settings
                .get("hooks")
                .and_then(Value::as_object)
                .is_some_and(|hooks| {
                    hooks
                        .values()
                        .filter_map(Value::as_array)
                        .any(|list| list.iter().any(is_our_hook))
                });
            let skill =
                std::fs::read_to_string(config.join("skills").join(SERVER_NAME).join("SKILL.md"))
                    .is_ok_and(|text| text.contains(SKILL_MARKER));
            let report = json!({
                "claude": { "installed": find_executable("claude").is_some(), "mcp_registered": mcp_registered("claude"), "hooks": hooks, "skill": skill },
                "codex": { "installed": find_executable("codex").is_some(), "mcp_registered": mcp_registered("codex") },
            });
            app.out.emit(&report, |style| {
                let flag = |value: &Value| match value.as_bool() {
                    Some(true) => style.green("yes"),
                    Some(false) => style.dim("no"),
                    None => style.dim("unknown"),
                };
                let mut lines = Vec::new();
                for provider in ["claude", "codex"] {
                    let entry = &report[provider];
                    if entry["installed"] != true {
                        lines.push(format!("{provider:<8} {}", style.dim("not installed")));
                        continue;
                    }
                    let mut line = format!("{provider:<8} mcp {}", flag(&entry["mcp_registered"]));
                    if provider == "claude" {
                        line.push_str(&format!(" · hooks {} · skill {}", flag(&entry["hooks"]), flag(&entry["skill"])));
                    }
                    lines.push(line);
                }
                lines.push(style.dim("Install with `agent-runner integration install <claude|codex>` (preview first)."));
                lines.join("\n")
            });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_are_added_once_and_removed_without_touching_other_settings() {
        let original = json!({
            "model": "opus",
            "hooks": { "SessionStart": [{ "hooks": [{ "type": "command", "command": "other-tool start" }] }] }
        });
        let (installed, changed) = add_hooks(&original, "\"C:/bin/agent-runner.exe\" hook claude");
        assert!(changed);
        assert_eq!(installed["model"], "opus");
        assert_eq!(
            installed["hooks"]["SessionStart"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(
            installed["hooks"]["SessionEnd"].as_array().map(Vec::len),
            Some(1)
        );
        let (again, changed_again) =
            add_hooks(&installed, "\"C:/bin/agent-runner.exe\" hook claude");
        assert!(!changed_again);
        assert_eq!(again, installed);
        let (removed, removed_changed) = remove_hooks(&installed);
        assert!(removed_changed);
        assert_eq!(removed, original);
    }

    #[test]
    fn uninstall_keeps_other_commands_that_share_an_entry() {
        let mixed = json!({
            "hooks": { "SessionStart": [{ "matcher": "startup", "hooks": [
                { "type": "command", "command": "other-tool start" },
                { "type": "command", "command": "\"C:/bin/agent-runner.exe\" hook claude" }
            ] }] }
        });
        let (removed, changed) = remove_hooks(&mixed);
        assert!(changed);
        assert_eq!(
            removed,
            json!({ "hooks": { "SessionStart": [{ "matcher": "startup", "hooks": [
                { "type": "command", "command": "other-tool start" }
            ] }] } })
        );
    }
}
