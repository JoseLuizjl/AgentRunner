use std::path::PathBuf;

use agent_runner_config::{ConfigSource, ProjectConfig};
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
    in_repo: bool,
) -> CliResult {
    let root = App::require_dir(&path)?;
    let level = level
        .map(|value| value.parse::<OrganizationLevel>())
        .transpose()?;
    let outcome = registry::register_project(app.store()?, &root, None, name.as_deref())?;
    let project = outcome.project;
    let existing = app.project_config(&project)?;
    let repository_file = ProjectConfig::repository_path(&root);
    let keep = existing.source != ConfigSource::Default && !force;
    let config_path = if keep {
        existing.path.clone()
    } else if in_repo || existing.source == ConfigSource::Repository {
        repository_file
    } else {
        ProjectConfig::external_path(&app.paths, &project.slug)
    };
    let (config, created) = if keep {
        (existing.config, false)
    } else {
        (bootstrap::initial_config(&root, name.clone()), true)
    };
    if created {
        let hash = config.save_to(&config_path)?;
        if config_path.starts_with(&root) {
            app.store()?
                .set_trusted_config_hash(project.id, Some(&hash))?;
        }
    }
    let project = if level.is_some() {
        app.store()?
            .update_project_settings(project.id, None, None, None, level, None)?
    } else {
        project
    };
    let trusted = {
        let loaded = app.project_config(&project)?;
        let approved = app.store()?.trusted_config_hash(project.id)?;
        loaded.trusted(approved.as_deref())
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
            lines.push(style.dim("Edit it with `agent-runner project config --edit`. Next: add tasks with `agent-runner task add` or start with `agent-runner do \"<what you want>\"`."));
            lines.join("\n")
        },
    );
    Ok(())
}
