use agent_runner_engine::registry::{self, WorkspaceScan};
use serde_json::json;

use crate::app::App;
use crate::cli::WorkspaceCommand;
use crate::error::{CliError, CliResult};
use crate::output::{Style, relative_time, table};

fn render_scan(scan: &WorkspaceScan, style: &Style) -> String {
    let mut lines = vec![format!("{} {}", style.bold("Scanned"), scan.workspace)];
    for project in &scan.added {
        lines.push(format!(
            "  {} {:<24} {}",
            style.green("+"),
            project.slug,
            style.dim(&project.root_path)
        ));
    }
    if !scan.updated.is_empty() {
        lines.push(format!(
            "  {} {} already registered, refreshed",
            style.dim("="),
            scan.updated.len()
        ));
    }
    for project in &scan.missing {
        lines.push(format!(
            "  {} {:<24} {}",
            style.red("!"),
            project.slug,
            style.dim("missing on disk")
        ));
    }
    for candidate in &scan.relocation_candidates {
        lines.push(format!(
            "  {} {} may have moved to {} (run `agent-runner project move {} \"{}\"`)",
            style.yellow("?"),
            candidate.project,
            candidate.candidate_path,
            candidate.project,
            candidate.candidate_path
        ));
    }
    for issue in &scan.issues {
        lines.push(format!("  {} {}", style.yellow("warn"), issue));
    }
    if scan.added.is_empty() && scan.updated.is_empty() {
        lines.push(style.dim("  no projects found (increase --depth or check exclusions)"));
    }
    lines.join("\n")
}

pub fn run(app: &mut App, command: WorkspaceCommand) -> CliResult {
    match command {
        WorkspaceCommand::Add {
            path,
            name,
            depth,
            exclusions,
            no_scan,
        } => {
            let path = App::require_dir(&path)?;
            let name = name.unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string())
            });
            let workspace =
                app.store()?
                    .add_workspace(&path.to_string_lossy(), &name, depth, &exclusions)?;
            if no_scan {
                app.out.emit(&workspace, |style| {
                    format!("{} {}", style.green("Registered workspace"), workspace.path)
                });
                return Ok(());
            }
            app.out
                .progress(&format!("Scanning {} (depth {depth})…", workspace.path));
            let scan = registry::scan(app.store()?, &workspace)?;
            app.out
                .emit(&json!({ "workspace": workspace, "scan": scan }), |style| {
                    render_scan(&scan, style)
                });
            Ok(())
        }
        WorkspaceCommand::List => {
            let workspaces = app.store()?.list_workspaces()?;
            let projects = app.store()?.list_projects()?;
            app.out.emit(&workspaces, |style| {
                if workspaces.is_empty() {
                    return "No workspaces registered. Add one with `agent-runner workspace add <path>`.".to_string();
                }
                let rows: Vec<Vec<String>> = workspaces
                    .iter()
                    .map(|workspace| {
                        let count = projects.iter().filter(|p| p.workspace_id == Some(workspace.id)).count();
                        vec![
                            workspace.name.clone(),
                            workspace.path.clone(),
                            count.to_string(),
                            workspace.last_scanned_at.map(relative_time).unwrap_or_else(|| "never".into()),
                        ]
                    })
                    .collect();
                table(&["name", "path", "projects", "scanned"], &rows, style)
            });
            Ok(())
        }
        WorkspaceCommand::Scan { path } => {
            let workspaces = match path {
                Some(path) => {
                    let path = App::require_dir(&path)?;
                    let workspace = app
                        .store()?
                        .workspace_by_path(&path.to_string_lossy())?
                        .ok_or_else(|| {
                            CliError::not_found(format!(
                                "{} is not a registered workspace",
                                path.display()
                            ))
                            .with_hint("register it with `agent-runner workspace add <path>`")
                        })?;
                    vec![workspace]
                }
                None => app.store()?.list_workspaces()?,
            };
            if workspaces.is_empty() {
                return Err(CliError::not_found("no workspaces are registered")
                    .with_hint("register one with `agent-runner workspace add <path>`"));
            }
            let mut scans = Vec::new();
            for workspace in &workspaces {
                app.out.progress(&format!("Scanning {}…", workspace.path));
                scans.push(registry::scan(app.store()?, workspace)?);
            }
            app.out.emit(&scans, |style| {
                scans
                    .iter()
                    .map(|scan| render_scan(scan, style))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            });
            Ok(())
        }
        WorkspaceCommand::Remove { path } => {
            let key = agent_runner_config::normalize_path(&path)
                .unwrap_or(path)
                .to_string_lossy()
                .to_string();
            app.store()?.remove_workspace(&key)?;
            app.out.emit(&json!({ "removed": key }), |_| {
                format!("Removed workspace {key}. Its projects remain registered.")
            });
            Ok(())
        }
    }
}
