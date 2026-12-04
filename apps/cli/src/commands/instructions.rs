use std::path::{Path, PathBuf};

use agent_runner_config::ProjectConfig;
use serde_json::json;

use crate::app::App;
use crate::error::CliResult;

const START: &str = "<!-- agent-runner:start -->";
const END: &str = "<!-- agent-runner:end -->";

pub fn section(slug: &str, verify: &[String]) -> String {
    let mut text = format!(
        "{START}\n## Agent Runner\n\nTasks, progress and project memory for this repository are tracked by Agent Runner (project `{slug}`).\n\n"
    );
    text.push_str("- Before starting, check the current task with the `project_status` or `task_next` MCP tools, or `agent-runner task next`.\n");
    text.push_str("- Work on one task at a time and stay within its acceptance criteria.\n");
    if verify.is_empty() {
        text.push_str(
            "- No verification commands are configured yet; describe how you checked your work.\n",
        );
    } else {
        text.push_str("- A task only counts as done when these commands pass:\n");
        for command in verify {
            text.push_str(&format!("  - `{command}`\n"));
        }
    }
    text.push_str("- Record decisions and findings with `memory_add`; report blockers with `task_block` instead of guessing.\n");
    text.push_str(
        "- Don't mark tasks done yourself: `task_complete` runs the verification commands first.\n",
    );
    text.push_str(END);
    text.push('\n');
    text
}

pub fn upsert(existing: &str, block: &str) -> String {
    if let (Some(start), Some(end)) = (existing.find(START), existing.find(END))
        && end > start
    {
        let tail_start = end + END.len();
        let tail = existing[tail_start..].trim_start_matches(['\r', '\n']);
        let mut updated = format!("{}{}", &existing[..start], block);
        if !tail.is_empty() {
            updated.push('\n');
            updated.push_str(tail);
        }
        return updated;
    }
    if existing.trim().is_empty() {
        return block.to_string();
    }
    format!("{}\n\n{block}", existing.trim_end())
}

pub fn run(app: &mut App, write: bool) -> CliResult {
    let project = app.project()?;
    let root = Path::new(&project.root_path);
    let (config, _) = ProjectConfig::load(root)?;
    let verify: Vec<String> = config.verify.iter().map(|v| v.run.clone()).collect();
    let block = section(&project.slug, &verify);
    let mut targets: Vec<PathBuf> = vec![root.join("AGENTS.md")];
    if root.join("CLAUDE.md").is_file() {
        targets.push(root.join("CLAUDE.md"));
    }
    let mut changed = Vec::new();
    for target in &targets {
        let existing = std::fs::read_to_string(target).unwrap_or_default();
        let updated = upsert(&existing, &block);
        if updated != existing {
            if write {
                std::fs::write(target, &updated)?;
            }
            changed.push(target.clone());
        }
    }
    app.out.emit(
        &json!({ "section": block, "files": changed, "written": write }),
        |style| {
            let mut text = block.clone();
            let names: Vec<String> = changed.iter().map(|p| p.display().to_string()).collect();
            if names.is_empty() {
                text.push_str(&format!("\n{}", style.dim("The instruction files are already up to date.")));
            } else if write {
                text.push_str(&format!("\n{} {}", style.green("Updated"), names.join(", ")));
            } else {
                text.push_str(&format!(
                    "\n{}",
                    style.dim(&format!(
                        "Would update {}; run with --write to apply. Only the marked section is replaced.",
                        names.join(", ")
                    ))
                ));
            }
            text
        },
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_only_the_marked_section() {
        let block = section("demo", &["cargo test".into()]);
        let fresh = upsert("# Notes\n\nKeep this.\n", &block);
        assert!(fresh.starts_with("# Notes\n\nKeep this.\n\n<!-- agent-runner:start -->"));
        assert!(fresh.contains("`cargo test`"));
        let newer = section("demo", &["cargo test --workspace".into()]);
        let updated = upsert(&format!("{fresh}\n## After\n"), &newer);
        assert!(updated.contains("cargo test --workspace"));
        assert!(!updated.contains("`cargo test`\n"));
        assert!(updated.contains("Keep this."));
        assert!(updated.trim_end().ends_with("## After"));
        assert_eq!(upsert(&updated, &newer), updated);
    }
}
