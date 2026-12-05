//! Changes made from the dashboard. Each handler does what the matching CLI command does, records
//! the dashboard as the actor, and refuses changes that would race with a running agent.

use agent_runner_core::{Priority, RunStatus, TaskStatus};
use agent_runner_engine::organizer::{self, TaskInput};
use agent_runner_providers::provider_names;
use agent_runner_store::{NewMilestone, NewTask, TaskPatch};
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;

use crate::api::{ApiError, ApiResult, store_task, with_store};
use crate::{CliLauncher, LaunchFailure, ServerState};

const ACTOR: &str = "dashboard";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTaskBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    #[serde(default)]
    acceptance_criteria: Vec<String>,
    #[serde(default)]
    labels: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    milestone: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskEdit {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    priority: Option<String>,
    /// A milestone key, or an empty string to remove the task from its milestone.
    #[serde(default)]
    milestone: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusChange {
    status: String,
    #[serde(default)]
    reason: Option<String>,
}

fn parse_priority(value: Option<&str>) -> Result<Option<Priority>, ApiError> {
    value
        .map(|text| {
            text.parse::<Priority>()
                .map_err(|_| ApiError::bad_request(format!("unknown priority '{text}'")))
        })
        .transpose()
}

fn cleaned(items: Vec<String>) -> Vec<String> {
    items
        .into_iter()
        .map(|item| item.trim().to_string())
        .filter(|item| !item.is_empty())
        .collect()
}

pub async fn create_task(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Json(body): Json<NewTaskBody>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let title = body.title.trim();
        if title.is_empty() {
            return Err(ApiError::bad_request("a task needs a title"));
        }
        let mut task = NewTask::titled(title);
        task.description = body
            .description
            .map(|d| d.trim().to_string())
            .filter(|d| !d.is_empty());
        task.priority = parse_priority(body.priority.as_deref())?.unwrap_or(Priority::Medium);
        task.acceptance_criteria = cleaned(body.acceptance_criteria);
        task.labels = cleaned(body.labels);
        let created = organizer::create_task(
            store,
            &project,
            TaskInput {
                task: Some(task),
                depends_on: cleaned(body.depends_on),
                feature_key: None,
                milestone_key: body.milestone.filter(|m| !m.trim().is_empty()),
            },
        )?;
        Ok(json!({ "task": created }))
    })
    .await
}

pub async fn edit_task(
    State(state): State<ServerState>,
    UrlPath((slug, key)): UrlPath<(String, String)>,
    Json(body): Json<TaskEdit>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let task = organizer::resolve_task(store, &project, &key)?;
        let milestone_id = match body.milestone.as_deref().map(str::trim) {
            None => None,
            Some("") => Some(None),
            Some(key) => Some(Some(store.milestone_by_key(project.id, key)?.id)),
        };
        let patch = TaskPatch {
            title: body.title,
            description: body.description,
            priority: parse_priority(body.priority.as_deref())?,
            milestone_id,
            ..TaskPatch::default()
        };
        let updated = store.update_task(task.id, &patch)?;
        Ok(json!({ "task": updated }))
    })
    .await
}

pub async fn change_task_status(
    State(state): State<ServerState>,
    UrlPath((slug, key)): UrlPath<(String, String)>,
    Json(body): Json<StatusChange>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let task = organizer::resolve_task(store, &project, &key)?;
        if task.status.is_active() || task.lease_owner.is_some() {
            return Err(ApiError::conflict(format!(
                "{} is being worked on; stop its run first",
                task.key
            )));
        }
        let reason = body
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|r| !r.is_empty());
        // Completing a task by hand is left to the CLI, where `task done --verify` runs the checks.
        let (to, reason) = match body.status.as_str() {
            "pending" => (TaskStatus::Pending, reason.or(Some("reopened"))),
            "cancelled" => (TaskStatus::Cancelled, reason.or(Some("cancelled by user"))),
            "blocked" => (
                TaskStatus::Blocked,
                Some(reason.ok_or_else(|| ApiError::bad_request("say why the task is blocked"))?),
            ),
            other => {
                return Err(ApiError::bad_request(format!(
                    "the dashboard can set a task to pending, blocked or cancelled, not '{other}'"
                )));
            }
        };
        let updated = store.transition_task(task.id, to, reason, ACTOR, None, None)?;
        Ok(json!({ "task": updated }))
    })
    .await
}

pub async fn stop_run(State(state): State<ServerState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let run = store.run(&id)?;
        if run.status.is_finished() {
            return Err(ApiError::conflict(format!(
                "the run is already {}",
                run.status
            )));
        }
        Ok(json!({ "run": store.request_run_stop(&run.id)? }))
    })
    .await
}

pub async fn pause_run(
    State(state): State<ServerState>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    with_store(&state, move |store| {
        let run = store.run(&id)?;
        if run.status.is_finished() || run.status == RunStatus::Paused {
            return Err(ApiError::conflict(format!(
                "the run is already {}",
                run.status
            )));
        }
        Ok(json!({ "run": store.request_run_pause(&run.id)? }))
    })
    .await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartRunBody {
    #[serde(default)]
    provider: Option<String>,
    #[serde(default)]
    tasks: Vec<String>,
    #[serde(default)]
    milestone: Option<String>,
    #[serde(default)]
    max_tasks: Option<u32>,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    isolate: bool,
}

const MAX_TASKS_PER_RUN: u32 = 1_000;

fn launcher(state: &ServerState) -> Result<CliLauncher, ApiError> {
    state.launcher.clone().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "starting runs is only available in the dashboard served by `agent-runner dashboard`",
        )
    })
}

async fn launch(launcher: CliLauncher, args: Vec<String>) -> ApiResult {
    tokio::task::spawn_blocking(move || launcher(&args))
        .await
        .map_err(|error| ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
        .map(Json)
        .map_err(ApiError::from)
}

impl From<LaunchFailure> for ApiError {
    fn from(failure: LaunchFailure) -> Self {
        let status = match failure.kind.as_str() {
            "not_found" => StatusCode::NOT_FOUND,
            "invalid" => StatusCode::BAD_REQUEST,
            "conflict" => StatusCode::CONFLICT,
            "unavailable" => StatusCode::SERVICE_UNAVAILABLE,
            "permission_required" => StatusCode::FORBIDDEN,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError::new(status, failure.message)
    }
}

/// Starts a background run through `agent-runner start --detach`. Every value is checked against
/// the store or the configuration first and passed as its own argument, never through a shell.
pub async fn start_run(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Json(body): Json<StartRunBody>,
) -> ApiResult {
    let launcher = launcher(&state)?;
    let paths = state.paths.clone();
    let args = store_task(&state, move |store| {
        let project = store.find_project(&slug)?;
        let mut args: Vec<String> = vec![
            "--project".into(),
            project.slug.clone(),
            "start".into(),
            "--detach".into(),
        ];
        if let Some(provider) = body.provider.map(|p| p.trim().to_string()).filter(|p| !p.is_empty()) {
            let config =
                agent_runner_config::AppConfig::load(&paths.config_file()).unwrap_or_default();
            if !provider_names(&config).contains(&provider) {
                return Err(ApiError::bad_request(format!("unknown provider '{provider}'")));
            }
            args.extend(["--provider".into(), provider]);
        }
        for key in cleaned(body.tasks) {
            let task = store.task_by_key(project.id, &key)?;
            args.extend(["--task".into(), task.key]);
        }
        if let Some(key) = body.milestone.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
            let milestone = store.milestone_by_key(project.id, &key)?;
            args.extend(["--milestone".into(), milestone.key]);
        }
        if let Some(count) = body.max_tasks {
            if count == 0 || count > MAX_TASKS_PER_RUN {
                return Err(ApiError::bad_request(format!(
                    "max_tasks must be between 1 and {MAX_TASKS_PER_RUN}"
                )));
            }
            args.extend(["--max-tasks".into(), count.to_string()]);
        }
        if let Some(mode) = body.mode.map(|m| m.trim().to_string()).filter(|m| !m.is_empty()) {
            let mode = mode
                .parse::<agent_runner_core::ExecutionMode>()
                .map_err(|error| ApiError::bad_request(error.to_string()))?;
            args.extend(["--run-mode".into(), mode.as_str().into()]);
        }
        if body.isolate {
            args.push("--isolate".into());
        } else if !store
            .list_runs(Some(project.id), &[RunStatus::Running], 1)?
            .is_empty()
        {
            return Err(ApiError::conflict(
                "a run is already working in this project's checkout; wait for it, stop it, or start an isolated run",
            ));
        }
        Ok(args)
    })
    .await?;
    launch(launcher, args).await
}

pub async fn resume_run(
    State(state): State<ServerState>,
    UrlPath(id): UrlPath<String>,
) -> ApiResult {
    let launcher = launcher(&state)?;
    let args = store_task(&state, move |store| {
        let run = store.run(&id)?;
        if !run.status.is_resumable() {
            return Err(ApiError::conflict(format!(
                "the run is {} and can't be resumed",
                run.status
            )));
        }
        Ok(vec!["resume".to_string(), "--detach".into(), run.id])
    })
    .await?;
    launch(launcher, args).await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewProjectBody {
    path: String,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectEdit {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMilestoneBody {
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MilestoneEdit {
    #[serde(default)]
    title: Option<String>,
    /// An empty string removes the description.
    #[serde(default)]
    description: Option<String>,
}

fn non_empty(value: Option<String>) -> Option<String> {
    value
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

/// Registers a directory as `agent-runner project add` does. Registration reads and indexes the
/// directory; it never writes into it.
pub async fn register_project(
    State(state): State<ServerState>,
    Json(body): Json<NewProjectBody>,
) -> ApiResult {
    let path = std::path::PathBuf::from(body.path.trim());
    if !path.is_absolute() {
        return Err(ApiError::bad_request("give the project's absolute path"));
    }
    if !path.is_dir() {
        return Err(ApiError::new(
            StatusCode::NOT_FOUND,
            format!("{} is not a directory", path.display()),
        ));
    }
    let path = agent_runner_config::normalize_path(&path)
        .map_err(|error| ApiError::bad_request(error.to_string()))?;
    with_store(&state, move |store| {
        let outcome = agent_runner_engine::registry::register_project(
            store,
            &path,
            None,
            non_empty(body.name).as_deref(),
        )?;
        Ok(json!(outcome))
    })
    .await
}

pub async fn edit_project(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Json(body): Json<ProjectEdit>,
) -> ApiResult {
    if body.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
        return Err(ApiError::bad_request("a project needs a name"));
    }
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let updated = store.update_project_settings(
            project.id,
            body.name.as_deref().map(str::trim),
            body.description.as_deref().map(str::trim),
            None,
            None,
            None,
        )?;
        Ok(json!({ "project": updated }))
    })
    .await
}

pub async fn create_milestone(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Json(body): Json<NewMilestoneBody>,
) -> ApiResult {
    let title = body.title.trim().to_string();
    if title.is_empty() {
        return Err(ApiError::bad_request("a milestone needs a title"));
    }
    let key = non_empty(body.key);
    if key.as_deref().is_some_and(|k| {
        !k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }) {
        return Err(ApiError::bad_request(
            "milestone keys use letters, digits, '-' and '_'",
        ));
    }
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let milestone = store.create_milestone(
            project.id,
            &NewMilestone {
                title,
                description: non_empty(body.description),
                key,
                source_ref: None,
            },
        )?;
        Ok(json!({ "milestone": milestone }))
    })
    .await
}

pub async fn edit_milestone(
    State(state): State<ServerState>,
    UrlPath((slug, key)): UrlPath<(String, String)>,
    Json(body): Json<MilestoneEdit>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let milestone = store.milestone_by_key(project.id, &key)?;
        let updated = store.update_milestone(
            milestone.id,
            body.title.as_deref(),
            body.description.as_deref(),
        )?;
        Ok(json!({ "milestone": updated }))
    })
    .await
}

pub async fn archive_project(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let archived = agent_runner_engine::registry::archive_project(store, &project)?;
        Ok(json!({ "project": archived }))
    })
    .await
}

pub async fn restore_project(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let restored = agent_runner_engine::registry::restore_project(store, &project)?;
        Ok(json!({ "project": restored }))
    })
    .await
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveProjectBody {
    /// The project's slug, typed by the user, as `--yes` is for the CLI.
    confirm: String,
}

pub async fn remove_project(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Json(body): Json<RemoveProjectBody>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        if body.confirm.trim() != project.slug {
            return Err(ApiError::bad_request(format!(
                "type {} to confirm that its tasks, memory and session history are deleted",
                project.slug
            )));
        }
        agent_runner_engine::registry::remove_project(store, &project)?;
        Ok(json!({ "removed": project.slug, "root": project.root_path }))
    })
    .await
}

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn conflict(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, message)
    }
}
