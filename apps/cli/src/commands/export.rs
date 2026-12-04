use std::path::PathBuf;

use agent_runner_engine::export;
use serde_json::json;

use crate::app::App;
use crate::error::CliResult;

pub fn run(app: &mut App, dir: Option<PathBuf>) -> CliResult {
    let project = app.project()?;
    let directory = dir.unwrap_or_else(|| app.paths.reports_dir().join(&project.slug));
    let written = {
        let paths = app.paths.clone();
        export::export_project(app.store()?, &paths, &project, &directory)?
    };
    app.out.emit(
        &json!({ "directory": directory, "files": written }),
        |style| {
            let mut lines = vec![format!(
                "{} {} to {}",
                style.green("Exported"),
                project.slug,
                directory.display()
            )];
            for path in &written {
                if let Some(name) = path.file_name() {
                    lines.push(format!("  {}", name.to_string_lossy()));
                }
            }
            lines.join("\n")
        },
    );
    Ok(())
}
