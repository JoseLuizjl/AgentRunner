//! Changes made from the dashboard. Each handler does what the matching CLI command does, records
//! the dashboard as the actor, and refuses changes that would race with a running agent.

use agent_runner_core::{Priority, RunStatus, TaskStatus};
use agent_runner_engine::organizer::{self, TaskInput};
use agent_runner_store::{NewTask, TaskPatch};
use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::json;

use crate::ServerState;
use crate::api::{ApiError, ApiResult, with_store};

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

impl ApiError {
    pub fn bad_request(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn conflict(message: impl Into<String>) -> ApiError {
        ApiError::new(StatusCode::CONFLICT, message)
    }
}
