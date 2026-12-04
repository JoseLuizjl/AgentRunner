use std::collections::BTreeMap;
use std::path::Path;

use agent_runner_config::ProjectConfig;
use agent_runner_core::TaskStatus;
use agent_runner_engine::organizer;
use agent_runner_git::Git;
use agent_runner_store::TaskFilter;
use chrono::Utc;
use serde_json::json;

use crate::app::App;
use crate::error::CliResult;

pub fn run(app: &mut App) -> CliResult {
    let project = app.project()?;
    let root = Path::new(&project.root_path);
    let (config, hash) = ProjectConfig::load(root)?;
    let trusted = match &hash {
        Some(hash) => {
            app.store()?.trusted_config_hash(project.id)?.as_deref() == Some(hash.as_str())
        }
        None => false,
    };
    let git = Git::try_open(root).and_then(|git| git.status().ok());
    let documents = app.store()?.list_documents(project.id, None)?.len();
    let tasks = app
        .store()?
        .list_tasks(project.id, &TaskFilter::default())?;
    let mut by_status: BTreeMap<String, usize> = BTreeMap::new();
    for task in &tasks {
        *by_status
            .entry(task.status.as_str().to_string())
            .or_default() += 1;
    }
    let open: Vec<_> = tasks.iter().filter(|t| !t.status.is_terminal()).collect();
    let without_criteria = open
        .iter()
        .filter(|t| t.acceptance_criteria.is_empty())
        .count();
    let blocked: Vec<_> = tasks
        .iter()
        .filter(|t| matches!(t.status, TaskStatus::Blocked | TaskStatus::Failed))
        .map(|t| json!({ "key": t.key, "status": t.status, "reason": t.blocked_reason }))
        .collect();
    let graph = organizer::graph_view(app.store()?, &project)?;
    let next = organizer::next_task(app.store()?, &project, &Default::default())?;
    let runs = app.store()?.list_runs(Some(project.id), &[], 5)?;
    let sessions = app.store()?.list_sessions(Some(project.id), 10_000)?;
    let reported: Vec<_> = sessions
        .iter()
        .filter(|s| s.usage.input_tokens.is_some())
        .collect();
    let tokens: u64 = reported
        .iter()
        .map(|s| {
            s.usage.input_tokens.unwrap_or(0)
                + s.usage.output_tokens.unwrap_or(0)
                + s.usage.cache_read_tokens.unwrap_or(0)
                + s.usage.cache_write_tokens.unwrap_or(0)
        })
        .sum();
    let memories = app
        .store()?
        .list_memories(project.id, &[], None, 10_000)?
        .len();
    let proposed = app
        .store()?
        .list_requirements(project.id)?
        .iter()
        .filter(|r| r.status.as_str() == "proposed")
        .count();
    let mut advice = Vec::new();
    if config.verify.is_empty() {
        advice.push("No verification commands are configured, so completed tasks can only be agent-reported. Add [[verify]] entries to .agent-runner/project.toml.".to_string());
    } else if !trusted {
        advice.push("The verification commands are not approved. Review them with `agent-runner project trust` and approve with --yes.".to_string());
    }
    if git.is_none() {
        advice.push("The project is not a git repository, so Agent Runner can't see what a session changed.".to_string());
    }
    if without_criteria > 0 {
        advice.push(format!("{without_criteria} open task(s) have no acceptance criteria; agents and reviewers have nothing concrete to check them against."));
    }
    if !blocked.is_empty() {
        advice.push(format!(
            "{} task(s) are blocked or failed and hold up their dependents.",
            blocked.len()
        ));
    }
    if proposed > 0 {
        advice.push(format!(
            "{proposed} proposed requirement(s) are waiting for review."
        ));
    }
    let report = json!({
        "project": { "name": project.name, "slug": project.slug, "mode": project.mode, "level": project.org_level, "stack": project.stack, "profiles": project.profiles },
        "repository": git.as_ref().map(|s| json!({ "branch": s.branch, "changes": s.changes.len(), "ahead": s.ahead, "behind": s.behind })),
        "documents": documents,
        "verification": { "commands": config.verify.iter().map(|v| &v.run).collect::<Vec<_>>(), "trusted": trusted },
        "backlog": { "total": tasks.len(), "by_status": by_status, "without_acceptance_criteria": without_criteria, "critical_path": graph.critical_path, "next": next.task.map(|t| t.key), "blocked": blocked },
        "runs": runs.iter().map(|r| json!({ "id": r.id, "status": r.status, "exit_reason": r.exit_reason, "tasks_completed": r.tasks_completed, "sessions": r.iterations })).collect::<Vec<_>>(),
        "usage": { "sessions": sessions.len(), "sessions_with_usage": reported.len(), "tokens": tokens },
        "memories": memories,
        "proposed_requirements": proposed,
        "advice": advice,
        "generated_at": Utc::now(),
    });
    app.out.emit(&report, |style| {
        let mut lines = vec![format!(
            "{} ({}, {} · {})",
            style.bold(&project.name),
            project.slug,
            project.mode.as_str(),
            project.org_level.as_str()
        )];
        if !project.stack.is_empty() {
            lines.push(format!("stack        {}", project.stack.join(", ")));
        }
        match &git {
            Some(status) => lines.push(format!(
                "repository   {} · {} uncommitted change(s) · ↑{} ↓{}",
                status.branch.as_deref().unwrap_or("(detached)"),
                status.changes.len(),
                status.ahead,
                status.behind
            )),
            None => lines.push("repository   not a git repository".into()),
        }
        lines.push(format!("documents    {documents} indexed"));
        lines.push(format!(
            "verification {} command(s), {}",
            config.verify.len(),
            if config.verify.is_empty() {
                "none configured"
            } else if trusted {
                "approved"
            } else {
                "not approved"
            }
        ));
        let counts: Vec<String> = by_status.iter().map(|(k, v)| format!("{v} {k}")).collect();
        lines.push(format!(
            "backlog      {} task(s): {}",
            tasks.len(),
            counts.join(", ")
        ));
        if !graph.critical_path.is_empty() {
            lines.push(format!("critical     {}", graph.critical_path.join(" → ")));
        }
        lines.push(format!(
            "usage        {} session(s), {} tokens reported by providers",
            sessions.len(),
            tokens
        ));
        lines.push(format!("memory       {memories} entries"));
        if !advice.is_empty() {
            lines.push(String::new());
            lines.push(style.bold("Worth looking at"));
            for item in &advice {
                lines.push(format!("  - {item}"));
            }
        }
        lines.join("\n")
    });
    Ok(())
}
