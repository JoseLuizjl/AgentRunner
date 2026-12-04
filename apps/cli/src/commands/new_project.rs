use std::path::PathBuf;

use agent_runner_process::{ProcessSpec, run as run_process};

use crate::app::App;
use crate::commands::{init, plan};
use crate::error::{CliError, CliResult};

pub fn run(
    app: &mut App,
    path: PathBuf,
    name: Option<String>,
    spec: Option<PathBuf>,
    level: Option<String>,
) -> CliResult {
    if path.exists()
        && std::fs::read_dir(&path)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(true)
    {
        return Err(CliError::invalid(format!(
            "{} already exists and is not empty",
            path.display()
        ))
        .with_hint("for an existing project, run `agent-runner init` inside it"));
    }
    let spec = match spec {
        Some(spec) => Some(
            std::fs::canonicalize(&spec)
                .map_err(|error| CliError::not_found(format!("{}: {error}", spec.display())))?,
        ),
        None => None,
    };
    std::fs::create_dir_all(&path)?;
    let display_name = name.clone().unwrap_or_else(|| {
        path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "New project".into())
    });
    let output = run_process(
        &ProcessSpec::new("git")
            .args(["init", "-q", "-b", "main"])
            .cwd(&path),
    )?;
    if !output.success() {
        return Err(CliError::failure(format!(
            "git init failed: {}",
            output.combined().trim()
        )));
    }
    std::fs::write(path.join("README.md"), format!("# {display_name}\n"))?;
    init::run(app, path.clone(), name, level, false, false)?;
    if let Some(spec) = spec {
        app.use_project(std::fs::canonicalize(&path)?.to_string_lossy().to_string());
        plan::run(app, Some(spec), None, None, true)?;
    }
    app.out.progress(&format!(
        "Created {}. Next: add verification commands with `agent-runner project config --edit` once the project builds, then `agent-runner start`.",
        path.display()
    ));
    Ok(())
}
