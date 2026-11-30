use agent_runner_engine::github::{self, Resource};
use serde_json::{Value, json};

use crate::app::App;
use crate::cli::GithubCommand;
use crate::error::CliResult;
use crate::output::{Style, relative_time, table};

fn s(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn render(resource: Resource, data: &Value, style: &Style) -> String {
    let items = data.as_array().cloned().unwrap_or_default();
    match resource {
        Resource::Repository => format!(
            "{} {}\n{}\ndefault branch {} · {}",
            style.bold(&s(data, "nameWithOwner")),
            style.dim(&s(data, "visibility").to_lowercase()),
            s(data, "description"),
            data.pointer("/defaultBranchRef/name")
                .and_then(Value::as_str)
                .unwrap_or("?"),
            s(data, "url")
        ),
        Resource::Issues | Resource::PullRequests => {
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|item| {
                    let mut state = s(item, "state").to_lowercase();
                    if item.get("isDraft").and_then(Value::as_bool) == Some(true) {
                        state = "draft".into();
                    }
                    vec![
                        format!(
                            "#{}",
                            item.get("number").and_then(Value::as_i64).unwrap_or(0)
                        ),
                        style.status(&state),
                        s(item, "title"),
                        item.pointer("/author/login")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                    ]
                })
                .collect();
            table(&["number", "state", "title", "author"], &rows, style)
        }
        Resource::Runs => {
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|item| {
                    let conclusion = s(item, "conclusion");
                    let state = if conclusion.is_empty() {
                        s(item, "status")
                    } else {
                        conclusion
                    };
                    let state = match state.as_str() {
                        "success" => "passed".to_string(),
                        "failure" => "failed".to_string(),
                        "in_progress" => "running".to_string(),
                        other => other.to_string(),
                    };
                    vec![
                        s(item, "workflowName"),
                        style.status(&state),
                        s(item, "headBranch"),
                        s(item, "event"),
                        s(item, "createdAt"),
                    ]
                })
                .collect();
            table(
                &["workflow", "result", "branch", "event", "created"],
                &rows,
                style,
            )
        }
        Resource::Releases => {
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|item| {
                    let mut flags = Vec::new();
                    for (key, label) in [
                        ("isLatest", "latest"),
                        ("isPrerelease", "pre-release"),
                        ("isDraft", "draft"),
                    ] {
                        if item.get(key).and_then(Value::as_bool) == Some(true) {
                            flags.push(label);
                        }
                    }
                    vec![
                        s(item, "tagName"),
                        s(item, "name"),
                        flags.join(", "),
                        s(item, "publishedAt"),
                    ]
                })
                .collect();
            table(&["tag", "name", "flags", "published"], &rows, style)
        }
        Resource::Milestones => {
            let rows: Vec<Vec<String>> = items
                .iter()
                .map(|item| {
                    let open = item.get("open_issues").and_then(Value::as_i64).unwrap_or(0);
                    let closed = item
                        .get("closed_issues")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    vec![
                        s(item, "title"),
                        s(item, "state"),
                        format!("{closed}/{}", open + closed),
                        s(item, "due_on"),
                    ]
                })
                .collect();
            table(&["milestone", "state", "closed", "due"], &rows, style)
        }
    }
}

fn show(app: &mut App, resource: Resource, refresh: bool) -> CliResult {
    let project = app.project()?;
    let cached = github::cached(
        app.store()?,
        &project,
        resource,
        refresh,
        chrono::Duration::minutes(15),
    )?;
    app.out.emit(&cached, |style| {
        let mut text = render(resource, &cached.data, style);
        if text.trim().is_empty() {
            text = "Nothing to show.".into();
        }
        let freshness = format!("fetched {}", relative_time(cached.fetched_at));
        text.push_str(&format!("\n{}", style.dim(&freshness)));
        if let Some(error) = &cached.error {
            text.push_str(&format!(
                "\n{} showing cached data: {error}",
                style.yellow("warn")
            ));
        }
        text
    });
    Ok(())
}

pub fn run(app: &mut App, command: GithubCommand) -> CliResult {
    match command {
        GithubCommand::Status => {
            let project = app.project()?;
            let repository = github::repository_for(&project)?;
            let auth = github::auth_status();
            let mut cached = Vec::new();
            for resource in Resource::ALL {
                if let Some((_, fetched)) = app.store()?.github_cache(project.id, resource.key())? {
                    cached.push(json!({ "resource": resource, "fetched_at": fetched }));
                }
            }
            let auth_text = match &auth {
                Ok(text) => text.clone(),
                Err(error) => error.to_string(),
            };
            app.out.emit(&json!({ "repository": repository, "authenticated": auth.is_ok(), "auth": auth_text, "cache": cached }), |style| {
                let state = if auth.is_ok() { style.green("authenticated") } else { style.red("not available") };
                let mut lines = vec![format!("{} {repository}", style.bold("GitHub")), format!("gh {state}: {auth_text}")];
                if cached.is_empty() {
                    lines.push(style.dim("nothing cached yet; run `agent-runner github sync`"));
                }
                for entry in &cached {
                    lines.push(format!("  {:<14} {}", entry["resource"].as_str().unwrap_or(""), style.dim(entry["fetched_at"].as_str().unwrap_or(""))));
                }
                lines.join("\n")
            });
            Ok(())
        }
        GithubCommand::Sync => {
            let project = app.project()?;
            let report = github::sync(app.store()?, &project, Resource::ALL)?;
            app.out.emit(&report, |style| {
                let mut lines = vec![format!(
                    "{} {} ({} resources)",
                    style.green("Synced"),
                    report.repository,
                    report.synced.len()
                )];
                for (resource, error) in &report.failed {
                    lines.push(format!(
                        "{} {}: {error}",
                        style.yellow("warn"),
                        resource.key()
                    ));
                }
                lines.join("\n")
            });
            Ok(())
        }
        GithubCommand::Issues { refresh } => show(app, Resource::Issues, refresh),
        GithubCommand::Prs { refresh } => show(app, Resource::PullRequests, refresh),
        GithubCommand::Runs { refresh } => show(app, Resource::Runs, refresh),
        GithubCommand::Releases { refresh } => show(app, Resource::Releases, refresh),
        GithubCommand::Milestones { refresh } => show(app, Resource::Milestones, refresh),
        GithubCommand::Repo { refresh } => show(app, Resource::Repository, refresh),
    }
}
