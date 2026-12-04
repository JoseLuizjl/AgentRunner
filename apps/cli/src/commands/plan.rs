use std::path::PathBuf;
use std::time::Duration;

use agent_runner_core::{SessionOrigin, SessionStatus};
use agent_runner_engine::spec::{self, Change, ImportPlan, ParsedSpec};
use agent_runner_process::CancelFlag;
use agent_runner_providers::{AgentExecutor, ExecutionRequest};
use agent_runner_store::{NewSession, SessionOutcome};
use serde_json::json;

use crate::app::App;
use crate::error::{CliError, CliResult};
use crate::output::Style;

const MAX_PROMPT_CHARS: usize = 400_000;

fn describe_sources(sources: &[String]) -> String {
    if sources.len() <= 3 {
        return sources.join(", ");
    }
    let mut prefix = sources[0].as_str();
    for source in &sources[1..] {
        while !source.starts_with(prefix) {
            prefix = match prefix.trim_end_matches('/').rfind('/') {
                Some(index) => &prefix[..=index],
                None => "",
            };
        }
    }
    let prefix = prefix.trim_end_matches('/');
    if prefix.is_empty() {
        format!("{} files", sources.len())
    } else {
        format!("{} files under {prefix}", sources.len())
    }
}

fn render(plan: &ImportPlan, applied: bool, style: &Style) -> String {
    let mark = |change: Change| {
        if change == Change::New {
            style.green("+")
        } else {
            style.dim("=")
        }
    };
    let mut lines = vec![format!(
        "{} {}",
        style.bold("Plan from"),
        describe_sources(&plan.sources)
    )];
    if !plan.milestones.is_empty() {
        lines.push(format!("\n{}", style.bold("Milestones")));
        for (milestone, change) in &plan.milestones {
            lines.push(format!("  {} {}", mark(*change), milestone.title));
        }
    }
    let titles: std::collections::HashMap<&str, &str> = plan
        .tasks
        .iter()
        .map(|t| (t.task.local_id.as_str(), t.task.title.as_str()))
        .collect();
    if !plan.tasks.is_empty() {
        let new = plan
            .tasks
            .iter()
            .filter(|t| t.change == Change::New)
            .count();
        lines.push(format!(
            "\n{} {}",
            style.bold("Tasks"),
            style.dim(&format!(
                "({new} new, {} already imported)",
                plan.tasks.len() - new
            ))
        ));
        for planned in &plan.tasks {
            let task = &planned.task;
            let mut line = format!("  {} {}", mark(planned.change), task.title);
            if task.priority != agent_runner_core::Priority::Medium {
                line.push_str(&style.dim(&format!(" [{}]", task.priority)));
            }
            if task.completed {
                line.push_str(&style.dim(" (already done)"));
            }
            if let Some(key) = &planned.existing_key {
                line.push_str(&style.dim(&format!(" = {key}")));
            }
            if !task.depends_on.is_empty() {
                let names: Vec<&str> = task
                    .depends_on
                    .iter()
                    .map(|d| titles.get(d.as_str()).copied().unwrap_or(d.as_str()))
                    .collect();
                line.push_str(&style.dim(&format!(" ← {}", names.join(", "))));
            }
            if !task.acceptance_criteria.is_empty() {
                line.push_str(
                    &style.dim(&format!(" · {} criteria", task.acceptance_criteria.len())),
                );
            }
            line.push_str(&style.dim(&format!("  {}", task.source_ref)));
            lines.push(line);
        }
    }
    let count = |items: &[(spec::SpecItem, Change)]| {
        items.iter().filter(|(_, c)| *c == Change::New).count()
    };
    if !plan.features.is_empty() || !plan.requirements.is_empty() {
        lines.push(format!(
            "\n{} {} new · {} {} new (requirements stay proposed until accepted)",
            style.bold("Features"),
            count(&plan.features),
            style.bold("Requirements"),
            count(&plan.requirements)
        ));
    }
    for warning in &plan.warnings {
        lines.push(format!("{} {warning}", style.yellow("warn")));
    }
    if !applied {
        let pending = plan.new_count();
        lines.push(String::new());
        lines.push(if pending == 0 {
            "Nothing new to import.".to_string()
        } else {
            format!("Preview only. Run again with --apply to create {pending} item(s).")
        });
    }
    lines.join("\n")
}

fn agent_plan(
    app: &mut App,
    provider: &str,
    sources: &[(String, String)],
) -> CliResult<ParsedSpec> {
    let project = app.project()?;
    let label = sources
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = String::new();
    for (name, body) in sources {
        text.push_str(&format!("\n\n--- {name} ---\n\n{body}"));
    }
    if text.chars().count() > MAX_PROMPT_CHARS {
        return Err(CliError::invalid(format!(
            "the specification is larger than {MAX_PROMPT_CHARS} characters; import it in parts or use deterministic import without --agent"
        )));
    }
    let prompt = spec::planning_prompt(&project, &label, &text);
    planning_session(app, provider, &prompt, &label)
}

fn planning_session(
    app: &mut App,
    provider: &str,
    prompt: &str,
    label: &str,
) -> CliResult<ParsedSpec> {
    let project = app.project()?;
    let agent = agent_runner_providers::resolve(provider, &app.config)
        .map_err(|error| CliError::unavailable(error.to_string()))?;
    let log_path = app
        .paths
        .sessions_dir()
        .join("plans")
        .join(format!(
            "{}.log",
            chrono::Utc::now().format("%Y%m%dT%H%M%S")
        ))
        .to_string_lossy()
        .to_string();
    let session = app.store()?.create_session(&NewSession {
        project_id: project.id,
        run_id: None,
        task_id: None,
        provider: agent.id().to_string(),
        model: None,
        origin: SessionOrigin::AgentRunner,
        objective: Some(format!("plan {label}")),
        attempt: 1,
        log_path: Some(log_path),
        native_session_id: None,
        start_tree: None,
    })?;
    app.out.progress(&format!(
        "Asking {} to plan from {label} (read-only)…",
        agent.display_name()
    ));
    let request = ExecutionRequest {
        cwd: PathBuf::from(&project.root_path),
        prompt: prompt.to_string(),
        model: None,
        resume_session: None,
        timeout: Duration::from_secs(30 * 60),
        prompt_file: None,
        allowed_commands: Vec::new(),
        read_only: true,
    };
    let log = session.log_path.clone().map(PathBuf::from);
    let outcome = agent.execute(
        &request,
        log.as_deref(),
        &CancelFlag::new(),
        &mut |_| {},
        &mut || {},
    );
    app.store()?.finish_session(
        &session.id,
        &SessionOutcome {
            status: Some(if outcome.succeeded {
                SessionStatus::Succeeded
            } else {
                SessionStatus::Failed
            }),
            exit_reason: outcome
                .failure
                .as_ref()
                .map(|f| format!("{}: {}", f.kind.as_str(), f.message)),
            native_session_id: outcome.native_session_id.clone(),
            model: outcome.model.clone(),
            usage: outcome.usage.clone(),
            files_changed: Vec::new(),
            summary: Some("planning session".into()),
            end_tree: None,
        },
    )?;
    if let Some(failure) = outcome.failure {
        return Err(CliError::unavailable(format!(
            "the planning session failed ({}): {}",
            failure.kind.as_str(),
            failure.message
        )));
    }
    let message = outcome.final_message.unwrap_or_default();
    Ok(spec::parse_agent_plan(&message, label)?)
}

fn store_prompts(app: &mut App, project_id: i64, prompts: &[(String, String)]) -> CliResult {
    for (name, body) in prompts {
        let stem = std::path::Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| name.clone());
        app.store()?.import_prompt(
            Some(project_id),
            &stem,
            "specification",
            body,
            Some(name),
            Some("imported by plan"),
        )?;
    }
    Ok(())
}

pub fn run(
    app: &mut App,
    import: Option<PathBuf>,
    prompt: Option<PathBuf>,
    agent: Option<String>,
    apply: bool,
) -> CliResult {
    let project = app.project()?;
    let path = match (&import, &prompt) {
        (Some(path), None) | (None, Some(path)) => path.clone(),
        (Some(_), Some(_)) => {
            return Err(CliError::invalid(
                "use either --import or --prompt, not both",
            ));
        }
        (None, None) => {
            return Err(CliError::invalid("nothing to plan")
                .with_hint("pass --import <file-or-directory> or --prompt <file>"));
        }
    };
    let loaded = spec::load_sources(&path, std::path::Path::new(&project.root_path))?;
    let sources = loaded.sources;
    if sources.is_empty() {
        let detail = loaded.warnings.first().cloned().unwrap_or_default();
        return Err(CliError::not_found(format!(
            "no Markdown, text or readable PDF files found in {}{}",
            path.display(),
            if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            }
        )));
    }
    let prompts: Vec<(String, String)> = if prompt.is_some() {
        sources.clone()
    } else {
        Vec::new()
    };
    let mut parsed = match agent {
        Some(provider) => agent_plan(app, &provider, &sources)?,
        None => spec::merge(
            sources
                .iter()
                .map(|(name, body)| spec::parse_markdown(name, body))
                .collect(),
        ),
    };
    parsed.warnings.extend(loaded.warnings);
    let labels = sources.into_iter().map(|(name, _)| name).collect();
    finish(app, labels, parsed, apply, &prompts)
}

fn finish(
    app: &mut App,
    labels: Vec<String>,
    parsed: ParsedSpec,
    apply: bool,
    prompts: &[(String, String)],
) -> CliResult {
    let project = app.project()?;
    let plan = spec::build_plan(app.store()?, &project, labels, parsed)?;
    if !apply {
        app.out
            .emit(&json!({ "applied": false, "plan": plan }), |style| {
                render(&plan, false, style)
            });
        return Ok(());
    }
    let report = spec::apply(app.store()?, &project, &plan)?;
    store_prompts(app, project.id, prompts)?;
    app.out.emit(&json!({ "applied": true, "plan": plan, "report": report }), |style| {
        format!(
            "{}\n\n{} {} task(s), {} milestone(s), {} dependency link(s), {} feature(s), {} proposed requirement(s)",
            render(&plan, true, style),
            style.green("Created"),
            report.tasks_created.len(),
            report.milestones_created,
            report.dependencies_created,
            report.features_created,
            report.requirements_created
        )
    });
    Ok(())
}

pub fn bootstrap(app: &mut App, agent: Option<String>, apply: bool) -> CliResult {
    let project = app.project()?;
    let prompt = {
        let paths = app.paths.clone();
        spec::bootstrap_prompt(app.store()?, &paths, &project)?
    };
    let Some(provider) = agent else {
        if app.out.format == crate::output::Format::Json {
            app.out
                .emit(&json!({ "prompt": prompt }), |_| String::new());
        } else {
            println!("{prompt}");
            app.out.progress("Paste this into any coding agent, or run `agent-runner bootstrap --agent <provider>` to let Agent Runner run it read-only and preview the resulting backlog.");
        }
        return Ok(());
    };
    let parsed = planning_session(app, &provider, &prompt, "PROJECT_BOOTSTRAP")?;
    finish(app, vec!["PROJECT_BOOTSTRAP".into()], parsed, apply, &[])
}

#[cfg(test)]
mod tests {
    use super::describe_sources;

    #[test]
    fn many_sources_are_summarized_by_their_common_folder() {
        let sources: Vec<String> = [
            "docs/a/one.md",
            "docs/a/two.md",
            "docs/b/three.md",
            "docs/four.md",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(describe_sources(&sources), "4 files under docs");
        assert_eq!(
            describe_sources(&sources[..2]),
            "docs/a/one.md, docs/a/two.md"
        );
        let unrelated: Vec<String> = ["a.md", "b.md", "c.md", "d.md"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(describe_sources(&unrelated), "4 files");
    }
}
