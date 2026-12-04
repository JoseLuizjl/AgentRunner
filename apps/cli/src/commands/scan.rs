use std::path::Path;

use agent_runner_engine::registry;
use serde_json::json;

use crate::app::App;
use crate::cli::WorkspaceCommand;
use crate::commands::workspace;
use crate::error::CliResult;

pub fn run(app: &mut App) -> CliResult {
    if !app.store()?.list_workspaces()?.is_empty() {
        workspace::run(app, WorkspaceCommand::Scan { path: None })?;
    }
    let projects = app.store()?.list_projects()?;
    let mut refreshed = Vec::new();
    for project in &projects {
        if !Path::new(&project.root_path).is_dir() {
            continue;
        }
        let report = registry::refresh_project(app.store()?, project)?;
        refreshed.push(json!({
            "project": project.slug,
            "documents_indexed": report.documents_indexed,
            "documents_removed": report.documents_removed,
        }));
    }
    let missing = registry::reconcile_missing(app.store()?)?;
    app.out.emit(
        &json!({ "refreshed": refreshed, "missing": missing }),
        |style| {
            let mut lines = vec![format!(
                "{} {} project(s)",
                style.bold("Refreshed"),
                refreshed.len()
            )];
            for item in &refreshed {
                let changed = item["documents_indexed"].as_u64().unwrap_or(0)
                    + item["documents_removed"].as_u64().unwrap_or(0);
                if changed > 0 {
                    lines.push(format!(
                        "  {}: {} document(s) updated, {} removed",
                        item["project"].as_str().unwrap_or_default(),
                        item["documents_indexed"],
                        item["documents_removed"]
                    ));
                }
            }
            lines.join("\n")
        },
    );
    Ok(())
}
