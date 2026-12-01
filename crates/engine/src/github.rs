use std::path::Path;
use std::time::Duration;

use agent_runner_core::Project;
use agent_runner_git::Git;
use agent_runner_process::{ProcessSpec, find_executable, run};
use agent_runner_store::Store;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;

use crate::{EngineError, EngineResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Resource {
    Repository,
    Issues,
    PullRequests,
    Runs,
    Releases,
    Milestones,
}

impl Resource {
    pub const ALL: &'static [Resource] = &[
        Resource::Repository,
        Resource::Issues,
        Resource::PullRequests,
        Resource::Runs,
        Resource::Releases,
        Resource::Milestones,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Resource::Repository => "repository",
            Resource::Issues => "issues",
            Resource::PullRequests => "pull_requests",
            Resource::Runs => "runs",
            Resource::Releases => "releases",
            Resource::Milestones => "milestones",
        }
    }

    fn args(self, repo: &str) -> Vec<String> {
        let owned = |items: &[&str]| {
            items
                .iter()
                .map(|item| item.to_string())
                .collect::<Vec<_>>()
        };
        match self {
            Resource::Repository => owned(&[
                "repo",
                "view",
                repo,
                "--json",
                "name,nameWithOwner,description,url,isPrivate,visibility,defaultBranchRef,pushedAt,stargazerCount",
            ]),
            Resource::Issues => owned(&[
                "issue",
                "list",
                "-R",
                repo,
                "--state",
                "all",
                "--limit",
                "100",
                "--json",
                "number,title,state,labels,author,updatedAt,url,milestone",
            ]),
            Resource::PullRequests => owned(&[
                "pr",
                "list",
                "-R",
                repo,
                "--state",
                "all",
                "--limit",
                "50",
                "--json",
                "number,title,state,isDraft,headRefName,baseRefName,author,updatedAt,url,reviewDecision",
            ]),
            Resource::Runs => owned(&[
                "run",
                "list",
                "-R",
                repo,
                "--limit",
                "30",
                "--json",
                "databaseId,name,workflowName,status,conclusion,headBranch,event,createdAt,url",
            ]),
            Resource::Releases => owned(&[
                "release",
                "list",
                "-R",
                repo,
                "--limit",
                "20",
                "--json",
                "tagName,name,publishedAt,isDraft,isPrerelease,isLatest",
            ]),
            Resource::Milestones => vec![
                "api".into(),
                format!("repos/{repo}/milestones?state=all&per_page=50"),
            ],
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Cached {
    pub resource: Resource,
    pub data: Value,
    pub fetched_at: DateTime<Utc>,
    pub fresh: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncReport {
    pub repository: String,
    pub synced: Vec<Resource>,
    pub failed: Vec<(Resource, String)>,
}

pub use agent_runner_discovery::sanitize_remote;

pub fn parse_github_remote(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let (authority_and_path, scp_like) = match trimmed.split_once("://") {
        Some((scheme, rest)) => {
            if !matches!(scheme, "https" | "http" | "ssh" | "git") {
                return None;
            }
            (rest, false)
        }
        None => (trimmed, true),
    };
    let (host_part, path) = if scp_like {
        authority_and_path.split_once(':')?
    } else {
        authority_and_path.split_once('/')?
    };
    let host = host_part
        .rsplit_once('@')
        .map_or(host_part, |(_, host)| host);
    let host = host.split_once(':').map_or(host, |(name, _)| name);
    if !host.eq_ignore_ascii_case("github.com") && !host.eq_ignore_ascii_case("www.github.com") {
        return None;
    }
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let owner = parts.next()?;
    let name = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let valid = |text: &str| {
        !text.is_empty()
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

pub fn repository_for(project: &Project) -> EngineResult<String> {
    let git = Git::try_open(Path::new(&project.root_path)).ok_or_else(|| {
        EngineError::NotFound(format!("{} is not a git repository", project.root_path))
    })?;
    let remote = git
        .remote_url("origin")
        .ok_or_else(|| EngineError::NotFound("the repository has no 'origin' remote".into()))?;
    parse_github_remote(&remote).ok_or_else(|| {
        EngineError::NotFound(format!(
            "origin ({}) is not a GitHub repository",
            sanitize_remote(&remote)
        ))
    })
}

fn gh(args: &[String]) -> EngineResult<String> {
    let program = find_executable("gh").ok_or_else(|| {
        EngineError::Unavailable(
            "GitHub CLI (gh) is not installed; install it and run `gh auth login`".into(),
        )
    })?;
    let output = run(&ProcessSpec::new(program)
        .args(args.iter().cloned())
        .env("GH_PROMPT_DISABLED", "1")
        .env("NO_COLOR", "1")
        .timeout(Duration::from_secs(60)))?;
    if output.success() {
        return Ok(output.stdout);
    }
    Err(classify_failure(&agent_runner_core::text::redact_secrets(
        output.combined().trim(),
    )))
}

fn classify_failure(message: &str) -> EngineError {
    let lower = message.to_ascii_lowercase();
    if lower.contains("gh auth login")
        || lower.contains("not logged")
        || lower.contains("authentication")
    {
        return EngineError::PermissionRequired(format!(
            "GitHub CLI is not authenticated: {message}"
        ));
    }
    if lower.contains("could not resolve to a repository")
        || lower.contains("http 404")
        || lower.contains("not found")
    {
        return EngineError::NotFound(format!("repository not found or access denied: {message}"));
    }
    if lower.contains("could not resolve")
        || lower.contains("error connecting")
        || lower.contains("timeout")
        || lower.contains("timed out")
    {
        return EngineError::Unavailable(format!("GitHub is not reachable: {message}"));
    }
    EngineError::Unavailable(message.to_string())
}

pub fn auth_status() -> EngineResult<String> {
    gh(&["auth".into(), "status".into()]).map(|text| {
        text.lines()
            .find(|l| l.contains("Logged in"))
            .unwrap_or("authenticated")
            .trim()
            .to_string()
    })
}

pub fn sync(
    store: &mut Store,
    project: &Project,
    resources: &[Resource],
) -> EngineResult<SyncReport> {
    let repository = repository_for(project)?;
    let mut report = SyncReport {
        repository: repository.clone(),
        synced: Vec::new(),
        failed: Vec::new(),
    };
    for resource in resources {
        match gh(&resource.args(&repository)).and_then(|text| {
            serde_json::from_str::<Value>(&text)
                .map_err(|error| EngineError::Invalid(format!("unexpected gh output: {error}")))
        }) {
            Ok(value) => {
                store.put_github_cache(project.id, resource.key(), &value)?;
                report.synced.push(*resource);
            }
            Err(EngineError::PermissionRequired(message)) if report.synced.is_empty() => {
                return Err(EngineError::PermissionRequired(message));
            }
            Err(error) => report.failed.push((*resource, error.to_string())),
        }
    }
    Ok(report)
}

pub fn cached(
    store: &mut Store,
    project: &Project,
    resource: Resource,
    refresh: bool,
    max_age: chrono::Duration,
) -> EngineResult<Cached> {
    let existing = store.github_cache(project.id, resource.key())?;
    let stale = existing
        .as_ref()
        .is_none_or(|(_, fetched)| Utc::now() - *fetched > max_age);
    let mut error = None;
    if refresh || stale {
        match sync(store, project, &[resource]) {
            Ok(report) => {
                if let Some((_, message)) = report.failed.first() {
                    error = Some(message.clone());
                }
            }
            Err(failure) => {
                if existing.is_none() {
                    return Err(failure);
                }
                error = Some(failure.to_string());
            }
        }
    }
    let (data, fetched_at) = store
        .github_cache(project.id, resource.key())?
        .ok_or_else(|| {
            EngineError::Unavailable(
                error
                    .clone()
                    .unwrap_or_else(|| "no cached GitHub data".into()),
            )
        })?;
    Ok(Cached {
        resource,
        data,
        fetched_at,
        fresh: error.is_none() && Utc::now() - fetched_at <= max_age,
        error,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_github_remotes() {
        for url in [
            "https://github.com/acme/app.git",
            "https://github.com/acme/app",
            "git@github.com:acme/app.git",
            "ssh://git@github.com/acme/app.git",
            "https://github.com/acme/app/",
        ] {
            assert_eq!(
                parse_github_remote(url).as_deref(),
                Some("acme/app"),
                "{url}"
            );
        }
        assert_eq!(parse_github_remote("https://gitlab.com/acme/app.git"), None);
        assert_eq!(parse_github_remote("https://github.com/acme"), None);
        assert_eq!(
            parse_github_remote("https://github.com/acme/app;rm -rf"),
            None
        );
        for url in [
            "https://notgithub.com/acme/app.git",
            "https://evil.example/github.com/acme/app",
            "git@evil.example:github.com/acme/app.git",
            "file:///srv/github.com/acme/app",
            "https://github.com/acme/app/tree/main",
        ] {
            assert_eq!(parse_github_remote(url), None, "{url}");
        }
        assert_eq!(
            parse_github_remote("https://user:token@github.com/acme/app.git").as_deref(),
            Some("acme/app")
        );
        assert_eq!(
            parse_github_remote("ssh://git@github.com:22/acme/app.git").as_deref(),
            Some("acme/app")
        );
    }

    #[test]
    fn missing_repositories_are_not_reported_as_network_failures() {
        let missing = classify_failure(
            "GraphQL: Could not resolve to a Repository with the name 'acme/gone'. (repository)",
        );
        assert!(matches!(missing, EngineError::NotFound(_)), "{missing}");
        let offline = classify_failure("error connecting to api.github.com");
        assert!(matches!(offline, EngineError::Unavailable(_)), "{offline}");
        let dns = classify_failure("dial tcp: lookup api.github.com: could not resolve host");
        assert!(matches!(dns, EngineError::Unavailable(_)), "{dns}");
        let auth = classify_failure("To get started with GitHub CLI, please run:  gh auth login");
        assert!(matches!(auth, EngineError::PermissionRequired(_)), "{auth}");
    }
}
