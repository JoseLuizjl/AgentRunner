use std::path::PathBuf;

use agent_runner_config::ProjectConfig;
use agent_runner_core::OrganizationLevel;
use agent_runner_engine::{bootstrap, registry};
use serde_json::json;

use crate::app::App;
use crate::error::CliResult;

pub fn run(
    app: &mut App,
    path: PathBuf,
    name: Option<String>,
    level: Option<String>,
    force: bool,
) -> CliResult {
    let root = App::require_dir(&path)?;
    let level = level
        .map(|value| value.parse::<OrganizationLevel>())
        .transpose()?;
    let outcome = registry::register_project(app.store()?, &root, None, name.as_deref())?;
    let project = outcome.project;
    let config_path = ProjectConfig::path_for(&root);
    let (config, created) = if ProjectConfig::exists(&root) && !force {
        let (config, _) = ProjectConfig::load(&root)?;
        (config, false)
    } else {
        (bootstrap::initial_config(&root, name.clone()), true)
    };
    if created {
        let hash = config.save(&root)?;
        app.store()?
            .set_trusted_config_hash(project.id, Some(&hash))?;
    }
    let project = if level.is_some() {
        app.store()?
            .update_project_settings(project.id, None, None, None, level, None)?
    } else {
        project
    };
    let trusted = {
        let (_, hash) = ProjectConfig::load(&root)?;
        hash.is_some() && app.store()?.trusted_config_hash(project.id)? == hash
    };
    app.out.emit(
        &json!({ "project": project, "config_path": config_path, "config_created": created, "verify": config.verify, "trusted": trusted }),
        |style| {
            let mut lines = vec![format!(
                "{} {} {}",
                style.green(if outcome.created { "Registered" } else { "Ready" }),
                style.bold(&project.name),
                style.dim(&format!("({} · {})", project.slug, project.key))
            )];
            if created {
                lines.push(format!("Wrote {}", config_path.display()));
            } else {
                lines.push(format!("Kept existing {}", config_path.display()));
            }
            if config.verify.is_empty() {
                lines.push(style.yellow("No verification commands detected. Add [[verify]] entries so completed work can be checked."));
            } else {
                lines.push("Verification gates:".to_string());
                for command in &config.verify {
                    let optional = if command.required { "" } else { " (optional)" };
                    lines.push(format!("  {:<10} {}{optional}", command.name, command.run));
                }
            }
            if !trusted && !config.verify.is_empty() {
                lines.push(style.yellow("The existing configuration is not trusted yet; review it and run `agent-runner project trust`."));
            }
            lines.push(style.dim("Next: add tasks with `agent-runner task add` and check `agent-runner task next`."));
            lines.join("\n")
        },
    );
    Ok(())
}
