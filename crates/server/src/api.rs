use std::collections::HashMap;
use std::convert::Infallible;
use std::path::Path;
use std::time::Duration;

use agent_runner_core::{
    ComponentKind, DocumentKind, FeatureMaturity, Project, ProjectState, RunStatus, Scheduler,
    SessionStatus, Task, TaskStatus,
};
use agent_runner_engine::{github, knowledge, organizer};
use agent_runner_git::Git;
use agent_runner_store::{Store, StoreError, TaskFilter};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::Stream;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{ServerState, actions};

pub struct ApiError {
    status: StatusCode,
    message: String,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            message: message.into(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.status, Json(json!({ "error": self.message }))).into_response()
    }
}

impl From<StoreError> for ApiError {
    fn from(error: StoreError) -> Self {
        let status = match error {
            StoreError::NotFound(_) => StatusCode::NOT_FOUND,
            StoreError::Conflict(_) | StoreError::Domain(_) => StatusCode::CONFLICT,
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError {
            status,
            message: error.to_string(),
        }
    }
}

impl From<agent_runner_engine::EngineError> for ApiError {
    fn from(error: agent_runner_engine::EngineError) -> Self {
        use agent_runner_engine::EngineError;
        let status = match &error {
            EngineError::NotFound(_) => StatusCode::NOT_FOUND,
            EngineError::Invalid(_) => StatusCode::BAD_REQUEST,
            EngineError::Store(StoreError::NotFound(_)) => StatusCode::NOT_FOUND,
            EngineError::Store(StoreError::Conflict(_) | StoreError::Domain(_)) => {
                StatusCode::CONFLICT
            }
            _ => StatusCode::INTERNAL_SERVER_ERROR,
        };
        ApiError {
            status,
            message: error.to_string(),
        }
    }
}

pub type ApiResult = Result<Json<Value>, ApiError>;

pub async fn with_store<F>(state: &ServerState, work: F) -> ApiResult
where
    F: FnOnce(&mut Store) -> Result<Value, ApiError> + Send + 'static,
{
    store_task(state, work).await.map(Json)
}

pub async fn store_task<T, F>(state: &ServerState, work: F) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&mut Store) -> Result<T, ApiError> + Send + 'static,
{
    let database = state.database.clone();
    tokio::task::spawn_blocking(move || {
        let mut store = Store::open(&database)?;
        work(&mut store)
    })
    .await
    .map_err(|error| ApiError {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        message: error.to_string(),
    })?
}

pub fn routes() -> Router<ServerState> {
    Router::new()
        .route("/health", get(health))
        .route("/overview", get(overview))
        .route("/projects", post(actions::register_project))
        .route(
            "/projects/{slug}",
            get(project).patch(actions::edit_project),
        )
        .route(
            "/projects/{slug}/milestones",
            post(actions::create_milestone),
        )
        .route("/projects/{slug}/archive", post(actions::archive_project))
        .route("/projects/{slug}/restore", post(actions::restore_project))
        .route("/projects/{slug}/remove", post(actions::remove_project))
        .route(
            "/projects/{slug}/milestones/{key}",
            patch(actions::edit_milestone),
        )
        .route(
            "/projects/{slug}/tasks",
            get(tasks).post(actions::create_task),
        )
        .route(
            "/projects/{slug}/tasks/{key}",
            get(task).patch(actions::edit_task),
        )
        .route(
            "/projects/{slug}/tasks/{key}/status",
            post(actions::change_task_status),
        )
        .route("/runs/{id}/stop", post(actions::stop_run))
        .route("/runs/{id}/pause", post(actions::pause_run))
        .route("/runs/{id}/resume", post(actions::resume_run))
        .route("/projects/{slug}/runs", post(actions::start_run))
        .route("/projects/{slug}/roadmap", get(roadmap))
        .route("/projects/{slug}/repository", get(repository))
        .route("/projects/{slug}/knowledge", get(knowledge_view))
        .route("/projects/{slug}/document", get(document))
        .route("/projects/{slug}/instructions", get(instructions))
        .route("/sessions", get(sessions))
        .route("/sessions/{id}", get(session))
        .route("/sessions/{id}/events", get(session_events))
        .route("/sessions/{id}/diff", get(session_diff))
        .route("/activity", get(activity))
        .route("/settings", get(settings))
        .route("/events", get(events))
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }))
}

struct Counts {
    total: usize,
    completed: usize,
    open: usize,
    running: usize,
    blocked: usize,
    failed: usize,
}

fn counts(tasks: &[Task]) -> Counts {
    let by = |status: TaskStatus| tasks.iter().filter(|t| t.status == status).count();
    Counts {
        total: tasks
            .iter()
            .filter(|t| t.status != TaskStatus::Cancelled)
            .count(),
        completed: by(TaskStatus::Completed),
        open: by(TaskStatus::Pending) + by(TaskStatus::Retrying) + by(TaskStatus::Waiting),
        running: by(TaskStatus::Running) + by(TaskStatus::Verifying),
        blocked: by(TaskStatus::Blocked),
        failed: by(TaskStatus::Failed),
    }
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

fn summary(store: &Store, project: &Project) -> Result<Value, ApiError> {
    let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
    let graph = store.task_graph(project.id)?;
    let c = counts(&tasks);
    let features = store.list_features(project.id)?;
    let verified = features.iter().filter(|f| f.maturity.is_done()).count();
    let runs = store.list_runs(
        Some(project.id),
        &[
            RunStatus::Running,
            RunStatus::Waiting,
            RunStatus::Paused,
            RunStatus::Queued,
        ],
        10,
    )?;
    let last_activity = store.last_event_at(project.id)?;
    let mut parts = Vec::new();
    let mut status = "quiet";
    if let Some(blocked) = tasks.iter().find(|t| t.status == TaskStatus::Blocked) {
        let held = graph.dependents_of(blocked.id).count();
        let reason = blocked
            .blocked_reason
            .clone()
            .unwrap_or_else(|| blocked.title.clone());
        parts.push(if held > 0 {
            format!("{reason} blocks {}.", plural(held, "task"))
        } else {
            format!("{reason}.")
        });
        status = "needs_you";
    }
    if c.failed > 0 {
        parts.push(format!("{} failed verification.", plural(c.failed, "task")));
        status = "needs_you";
    }
    let running_runs = runs
        .iter()
        .filter(|r| r.status == RunStatus::Running)
        .count();
    if running_runs > 0 {
        parts.push(format!("{} working.", plural(running_runs, "agent")));
        if status == "quiet" {
            status = "working";
        }
    }
    if let Some(waiting) = runs.iter().find(|r| r.status == RunStatus::Waiting) {
        let when = waiting
            .resume_at
            .map(|at| at.to_rfc3339())
            .unwrap_or_default();
        parts.push(format!(
            "Resumes by itself{}.",
            if when.is_empty() {
                String::new()
            } else {
                format!(" at {when}")
            }
        ));
        if status == "quiet" {
            status = "waiting";
        }
    }
    if runs.iter().any(|r| r.status == RunStatus::Paused) && status == "quiet" {
        status = "paused";
        parts.push("Paused.".into());
    }
    if project.state == ProjectState::Missing {
        status = "missing";
        parts.insert(0, "The project folder is missing.".into());
    }
    if parts.is_empty() {
        parts.push(if c.total == 0 {
            "No tasks yet.".to_string()
        } else if c.open == 0 && c.running == 0 {
            "All tasks are done.".to_string()
        } else {
            format!("{} left.", plural(c.open, "task"))
        });
    }
    let progress = if features.is_empty() {
        json!({ "done": c.completed, "total": c.total, "unit": "tasks" })
    } else {
        json!({ "done": verified, "total": features.len(), "unit": "features" })
    };
    Ok(json!({
        "slug": project.slug,
        "key": project.key,
        "name": project.name,
        "description": project.description,
        "stack": project.stack,
        "profiles": project.profiles,
        "mode": project.mode,
        "level": project.org_level,
        "state": project.state,
        "root": project.root_path,
        "status": status,
        "sentence": parts.join(" "),
        "progress": progress,
        "tasks": { "total": c.total, "completed": c.completed, "open": c.open, "running": c.running, "blocked": c.blocked, "failed": c.failed },
        "last_activity": last_activity,
    }))
}

async fn overview(State(state): State<ServerState>) -> ApiResult {
    with_store(&state, |store| {
        let projects = store.list_projects()?;
        let summaries = projects
            .iter()
            .filter(|p| p.state != ProjectState::Archived)
            .map(|p| summary(store, p))
            .collect::<Result<Vec<_>, _>>()?;
        let active_sessions = store
            .list_sessions(None, 200)?
            .into_iter()
            .filter(|s| s.status == SessionStatus::Running)
            .count();
        let archived: Vec<Value> = projects
            .iter()
            .filter(|p| p.state == ProjectState::Archived)
            .map(|p| json!({ "slug": p.slug, "name": p.name, "root": p.root_path }))
            .collect();
        Ok(json!({ "projects": summaries, "archived": archived, "active_sessions": active_sessions }))
    })
    .await
}

fn task_row(
    task: &Task,
    scheduler: &Scheduler<'_>,
    keys: &HashMap<i64, String>,
    graph: &agent_runner_core::TaskGraph,
) -> Value {
    let readiness = scheduler.readiness(task, Utc::now());
    json!({
        "key": task.key,
        "title": task.title,
        "status": task.status,
        "readiness": readiness.label(),
        "priority": task.priority,
        "kind": task.kind,
        "labels": task.labels,
        "attempts": task.attempts,
        "max_attempts": task.max_attempts,
        "blocked_reason": task.blocked_reason,
        "blocker_kind": task.blocker_kind,
        "completion_source": task.completion_source,
        "depends_on": graph.dependencies_of(task.id).filter_map(|id| keys.get(&id).cloned()).collect::<Vec<_>>(),
        "blocks": graph.dependents_of(task.id).count(),
        "milestone_id": task.milestone_id,
        "feature_id": task.feature_id,
        "updated_at": task.updated_at,
        "completed_at": task.completed_at,
    })
}

async fn project(State(state): State<ServerState>, UrlPath(slug): UrlPath<String>) -> ApiResult {
    let paths = state.paths.clone();
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
        let graph = store.task_graph(project.id)?;
        let scheduler = Scheduler::new(&tasks, &graph);
        let keys: HashMap<i64, String> = tasks.iter().map(|t| (t.id, t.key.clone())).collect();
        let milestones = store.list_milestones(project.id)?;
        let phases: Vec<Value> = milestones
            .iter()
            .map(|m| {
                let linked: Vec<&Task> = tasks.iter().filter(|t| t.milestone_id == Some(m.id)).collect();
                let done = linked.iter().filter(|t| t.status == TaskStatus::Completed).count();
                json!({ "key": m.key, "title": m.title, "done": done, "total": linked.len() })
            })
            .collect();
        let blocked: Vec<Value> = tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Blocked || t.status == TaskStatus::Failed)
            .map(|t| json!({ "key": t.key, "title": t.title, "status": t.status, "reason": t.blocked_reason, "holds": graph.dependents_of(t.id).count() }))
            .collect();
        let sessions = store.list_sessions(Some(project.id), 50)?;
        let working: Vec<Value> = tasks
            .iter()
            .filter(|t| t.status.is_active() || t.status == TaskStatus::Retrying)
            .map(|t| {
                let session = sessions.iter().find(|s| s.task_id == Some(t.id));
                json!({
                    "key": t.key,
                    "title": t.title,
                    "status": t.status,
                    "attempt": t.attempts + 1,
                    "provider": session.map(|s| s.provider.clone()),
                    "started_at": session.map(|s| s.started_at),
                })
            })
            .collect();
        let next: Vec<Value> = scheduler.ready_tasks(Utc::now()).into_iter().take(5).map(|t| task_row(t, &scheduler, &keys, &graph)).collect();
        let recent = store.recent_events(Some(project.id), None, 40)?;
        let recently: Vec<Value> = recent
            .iter()
            .rev()
            .filter(|e| {
                matches!(
                    e.kind.as_str(),
                    "task.completed"
                        | "task.attempt_failed"
                        | "task.blocked"
                        | "task.continued"
                        | "run.started"
                        | "run.finished"
                        | "run.waiting"
                        | "run.interrupted"
                        | "run.auto_resumed"
                        | "provider.fallback"
                        | "session.ended"
                        | "git.commit"
                )
            })
            .take(6)
            .map(|e| json!({ "kind": e.kind, "message": e.message, "at": e.created_at }))
            .collect();
        let verifications = store.verifications(project.id, None, 200)?;
        let mut latest_by_gate: HashMap<String, bool> = HashMap::new();
        for verification in &verifications {
            latest_by_gate.entry(verification.gate.clone()).or_insert(verification.passed);
        }
        let failing_checks = latest_by_gate.values().filter(|passed| !**passed).count();
        let repositories = store.list_components(project.id)?.iter().filter(|c| matches!(c.kind, ComponentKind::Repository | ComponentKind::Worktree)).count();
        let documents = store.list_documents(project.id, None)?.len();
        let (gates, gates_trusted) = match agent_runner_config::ProjectConfig::load_for(&paths, &project.slug, Path::new(&project.root_path)) {
            Ok(loaded) => {
                let approved = store.trusted_config_hash(project.id)?;
                let gates = loaded.config.verify.len();
                (gates, gates > 0 && loaded.trusted(approved.as_deref()))
            }
            Err(_) => (0, false),
        };
        let active_runs: Vec<Value> = store
            .list_runs(Some(project.id), &[RunStatus::Running, RunStatus::Waiting, RunStatus::Queued, RunStatus::Paused, RunStatus::Interrupted], 10)?
            .into_iter()
            .map(|run| json!({ "id": run.id, "status": run.status, "provider": run.provider, "workflow": run.workflow, "mode": run.mode, "target_branch": run.scope.target_branch, "tasks_completed": run.tasks_completed, "wait_reason": run.wait_reason, "resume_at": run.resume_at, "stop_requested": run.stop_requested, "pause_requested": run.pause_requested, "started_at": run.started_at.unwrap_or(run.created_at) }))
            .collect();
        let sessions_for_usage = store.list_sessions(Some(project.id), 10_000)?;
        let usage = agent_runner_core::UsageTotals::of(sessions_for_usage.iter().map(|s| &s.usage));
        let features = store.list_features(project.id)?;
        Ok(json!({
            "summary": summary(store, &project)?,
            "phases": phases,
            "features": { "total": features.len(), "verified": features.iter().filter(|f| f.maturity == FeatureMaturity::Verified || f.maturity == FeatureMaturity::ProductionReady).count() },
            "blocked": blocked,
            "working": working,
            "runs": active_runs,
            "next": next,
            "recently": recently,
            "about": { "gates": gates, "gates_trusted": gates_trusted, "checks": latest_by_gate.len(), "failing_checks": failing_checks, "repositories": repositories, "documents": documents, "usage": usage, "sessions": sessions.len() },
        }))
    })
    .await
}

async fn tasks(State(state): State<ServerState>, UrlPath(slug): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
        let graph = store.task_graph(project.id)?;
        let scheduler = Scheduler::new(&tasks, &graph);
        let keys: HashMap<i64, String> = tasks.iter().map(|t| (t.id, t.key.clone())).collect();
        let sessions = store.list_sessions(Some(project.id), 200)?;
        let milestones: HashMap<i64, Value> = store
            .list_milestones(project.id)?
            .into_iter()
            .map(|m| (m.id, json!({ "key": m.key, "title": m.title })))
            .collect();
        let rows: Vec<Value> = tasks
            .iter()
            .map(|t| {
                let mut row = task_row(t, &scheduler, &keys, &graph);
                if let Some(milestone) = t.milestone_id.and_then(|id| milestones.get(&id)) {
                    row["milestone"] = milestone.clone();
                }
                if let Some(session) = sessions
                    .iter()
                    .find(|s| s.task_id == Some(t.id) && s.status == SessionStatus::Running)
                {
                    row["session"] =
                        json!({ "provider": session.provider, "started_at": session.started_at });
                }
                row
            })
            .collect();
        Ok(json!({ "project": project.slug, "tasks": rows }))
    })
    .await
}

async fn task(
    State(state): State<ServerState>,
    UrlPath((slug, key)): UrlPath<(String, String)>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        Ok(serde_json::to_value(organizer::task_view(store, &project, &key)?).unwrap_or_default())
    })
    .await
}

async fn roadmap(State(state): State<ServerState>, UrlPath(slug): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
        let graph = store.task_graph(project.id)?;
        let scheduler = Scheduler::new(&tasks, &graph);
        let keys: HashMap<i64, String> = tasks.iter().map(|t| (t.id, t.key.clone())).collect();
        let entry = |t: &Task| task_row(t, &scheduler, &keys, &graph);
        let critical_path: Vec<String> = organizer::graph_view(store, &project)?.critical_path;
        let mut phases: Vec<Value> = store
            .list_milestones(project.id)?
            .iter()
            .map(|m| {
                let linked: Vec<Value> = tasks.iter().filter(|t| t.milestone_id == Some(m.id)).map(entry).collect();
                json!({ "key": m.key, "title": m.title, "description": m.description, "tasks": linked })
            })
            .collect();
        let unplanned: Vec<Value> = tasks.iter().filter(|t| t.milestone_id.is_none()).map(entry).collect();
        if !unplanned.is_empty() {
            phases.push(json!({ "key": null, "title": "Unscheduled", "description": null, "tasks": unplanned }));
        }
        let features: Vec<Value> = store
            .list_features(project.id)?
            .iter()
            .map(|f| {
                let linked = tasks.iter().filter(|t| t.feature_id == Some(f.id)).count();
                let done = tasks.iter().filter(|t| t.feature_id == Some(f.id) && t.status == TaskStatus::Completed).count();
                json!({ "key": f.key, "title": f.title, "maturity": f.maturity, "tasks": linked, "done": done, "updated_at": f.updated_at })
            })
            .collect();
        let requirements = store.list_requirements(project.id)?;
        Ok(json!({ "phases": phases, "features": features, "requirements": requirements, "critical_path": critical_path }))
    })
    .await
}

async fn repository(State(state): State<ServerState>, UrlPath(slug): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let root = Path::new(&project.root_path).to_path_buf();
        let mut repositories = Vec::new();
        for component in store.list_components(project.id)? {
            if !matches!(component.kind, ComponentKind::Repository | ComponentKind::Worktree) {
                continue;
            }
            let path = if Path::new(&component.path).is_absolute() { component.path.clone().into() } else { root.join(&component.path) };
            let Some(git) = Git::try_open(&path) else { continue };
            repositories.push(json!({
                "path": if component.path.is_empty() { ".".to_string() } else { component.path.clone() },
                "remote": component.vcs_remote,
                "status": git.status().ok(),
                "commits": git.log(10, None).unwrap_or_default(),
                "branches": git.branches().unwrap_or_default(),
            }));
        }
        let mut cached = serde_json::Map::new();
        for resource in github::Resource::ALL {
            if let Some((data, fetched_at)) = store.github_cache(project.id, resource.key())? {
                cached.insert(resource.key().to_string(), json!({ "data": data, "fetched_at": fetched_at }));
            }
        }
        Ok(json!({ "repositories": repositories, "github": cached, "github_repository": github::repository_for(&project).ok() }))
    })
    .await
}

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

async fn knowledge_view(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<SearchQuery>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        if let Some(text) = query.q.filter(|q| !q.trim().is_empty()) {
            return Ok(json!({ "results": knowledge::search(store, &project, &text, 20)? }));
        }
        let documents: Vec<Value> = store
            .list_documents(project.id, None)?
            .iter()
            .map(|d| json!({ "path": d.path, "title": d.title, "kind": d.kind, "size": d.size_bytes, "modified_at": d.modified_at }))
            .collect();
        let start_here: Vec<&Value> = documents
            .iter()
            .filter(|d| matches!(d["kind"].as_str(), Some("readme" | "instructions" | "contributing" | "architecture")))
            .collect();
        let memories = store.list_memories(project.id, &[], None, 50)?;
        let prompts = store.list_prompts(Some(project.id))?;
        Ok(json!({ "start_here": start_here, "documents": documents, "memories": memories, "prompts": prompts }))
    })
    .await
}

#[derive(Deserialize)]
struct DocumentQuery {
    path: String,
}

async fn document(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<DocumentQuery>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let item = knowledge::expand(store, &project, &format!("doc:{}", query.path))?;
        let kind = store
            .list_documents(project.id, None)?
            .into_iter()
            .find(|d| d.path == query.path)
            .map(|d| d.kind)
            .unwrap_or(DocumentKind::Document);
        Ok(json!({ "path": query.path, "kind": kind, "body": item.body, "truncated": item.truncated }))
    })
    .await
}

#[derive(Deserialize)]
struct ProjectQuery {
    project: Option<String>,
}

async fn sessions(
    State(state): State<ServerState>,
    Query(query): Query<ProjectQuery>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = query
            .project
            .map(|slug| store.find_project(&slug))
            .transpose()?;
        let projects: HashMap<i64, String> = store
            .list_projects()?
            .into_iter()
            .map(|p| (p.id, p.slug))
            .collect();
        let sessions: Vec<Value> = store
            .list_sessions(project.map(|p| p.id), 200)?
            .into_iter()
            .map(|s| {
                let mut value = serde_json::to_value(&s).unwrap_or_default();
                value["project"] = json!(projects.get(&s.project_id));
                value
            })
            .collect();
        Ok(json!({ "sessions": sessions }))
    })
    .await
}

async fn session(State(state): State<ServerState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let session = store.session(&id)?;
        let project = store.project(session.project_id)?;
        Ok(json!({ "session": session, "project": project.slug }))
    })
    .await
}

const SESSION_EVENT_PAGE: usize = 500;

#[derive(Deserialize)]
struct AfterQuery {
    after: Option<i64>,
}

/// One page of a session's events after `after`. The dashboard keeps the last id it has and asks
/// for what came later whenever the event stream reports a change, so a refresh or reconnect
/// picks up exactly where the page left off.
async fn session_events(
    State(state): State<ServerState>,
    UrlPath(id): UrlPath<String>,
    Query(query): Query<AfterQuery>,
) -> ApiResult {
    with_store(&state, move |store| {
        let session = store.session(&id)?;
        let events =
            store.session_events(&session.id, query.after.unwrap_or(0), SESSION_EVENT_PAGE)?;
        let more = events.len() == SESSION_EVENT_PAGE;
        Ok(json!({ "events": events, "more": more }))
    })
    .await
}

const SESSION_DIFF_BYTES: usize = 512 * 1024;

async fn session_diff(State(state): State<ServerState>, UrlPath(id): UrlPath<String>) -> ApiResult {
    with_store(&state, move |store| {
        let session = store.session(&id)?;
        let diff = agent_runner_engine::diff::session_diff(store, &session, SESSION_DIFF_BYTES)?;
        Ok(json!(diff))
    })
    .await
}

#[derive(Deserialize)]
struct ProviderQuery {
    provider: Option<String>,
}

/// Instruction files of a project as one provider sees them. Provider settings are read from the
/// user's configuration on each request, so edits show up without restarting the dashboard.
async fn instructions(
    State(state): State<ServerState>,
    UrlPath(slug): UrlPath<String>,
    Query(query): Query<ProviderQuery>,
) -> ApiResult {
    let paths = state.paths.clone();
    with_store(&state, move |store| {
        let project = store.find_project(&slug)?;
        let config = agent_runner_config::AppConfig::load(&paths.config_file()).unwrap_or_default();
        let providers = agent_runner_providers::provider_names(&config);
        let chosen = query
            .provider
            .or_else(|| config.default_provider.clone())
            .unwrap_or_else(|| providers[0].clone());
        let adapter =
            agent_runner_providers::adapter_id(&chosen, &config).unwrap_or_else(|| chosen.clone());
        let level = agent_runner_config::ProjectConfig::load_for(
            &paths,
            &project.slug,
            Path::new(&project.root_path),
        )
        .ok()
        .and_then(|loaded| loaded.config.execution.context)
        .unwrap_or(config.runs.context);
        let settings =
            agent_runner_providers::instructions::InstructionSettings::from_environment();
        let report = agent_runner_engine::instructions::instruction_report(
            store,
            &project,
            agent_runner_engine::instructions::ProviderInstructions {
                provider: &adapter,
                settings: &settings,
            },
            level,
            agent_runner_providers::instructions::global_instruction_files(&adapter),
        )?;
        Ok(json!({ "provider": chosen, "providers": providers, "report": report }))
    })
    .await
}

async fn activity(
    State(state): State<ServerState>,
    Query(query): Query<ProjectQuery>,
) -> ApiResult {
    with_store(&state, move |store| {
        let project = query.project.map(|slug| store.find_project(&slug)).transpose()?;
        let projects: HashMap<i64, String> = store.list_projects()?.into_iter().map(|p| (p.id, p.slug)).collect();
        let mut events = store.recent_events(project.map(|p| p.id), None, 150)?;
        events.reverse();
        let rows: Vec<Value> = events
            .into_iter()
            .filter(|e| !e.kind.starts_with("agent."))
            .map(|e| json!({ "id": e.id, "kind": e.kind, "message": e.message, "at": e.created_at, "project": e.project_id.and_then(|id| projects.get(&id).cloned()) }))
            .collect();
        Ok(json!({ "events": rows }))
    })
    .await
}

async fn settings(State(state): State<ServerState>) -> ApiResult {
    let paths = state.paths.clone();
    with_store(&state, move |store| {
        let config = agent_runner_config::AppConfig::load(&paths.config_file()).unwrap_or_default();
        let workspaces = store.list_workspaces()?;
        let daemon = std::fs::read_to_string(paths.run_dir().join("daemon.json"))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok());
        let daemon_running = daemon
            .as_ref()
            .and_then(|d| d["heartbeat_at"].as_str())
            .and_then(|at| chrono::DateTime::parse_from_rfc3339(at).ok())
            .is_some_and(|at| Utc::now() - at.with_timezone(&Utc) < chrono::Duration::seconds(60));
        Ok(json!({
            "version": env!("CARGO_PKG_VERSION"),
            "data_dir": paths.data_dir,
            "config_file": paths.config_file(),
            "default_provider": config.default_provider,
            "providers": config.providers.keys().collect::<Vec<_>>(),
            "run_providers": agent_runner_providers::provider_names(&config),
            "runs": config.runs,
            "workspaces": workspaces,
            "daemon": { "running": daemon_running, "state": daemon },
        }))
    })
    .await
}

async fn events(
    State(state): State<ServerState>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let database = state.database.clone();
    let start = tokio::task::spawn_blocking({
        let database = database.clone();
        move || {
            Store::open(&database)
                .and_then(|store| Ok((store.latest_event_id()?, store.change_fingerprint()?)))
                .unwrap_or_default()
        }
    })
    .await
    .unwrap_or_default();
    let stream = futures_util::stream::unfold(start, move |(last, fingerprint)| {
        let database = database.clone();
        async move {
            loop {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let database = database.clone();
                let observed = tokio::task::spawn_blocking(move || {
                    let store = Store::open(&database)?;
                    Ok::<_, agent_runner_store::StoreError>((
                        store.events_after(last, None, 100)?,
                        store.change_fingerprint()?,
                    ))
                })
                .await;
                let Ok(Ok((fresh, current))) = observed else {
                    continue;
                };
                if fresh.is_empty() && current == fingerprint {
                    continue;
                }
                let newest = fresh.last().map_or(last, |event| event.id);
                let projects: Vec<Option<i64>> = fresh.iter().map(|e| e.project_id).collect();
                let event = Event::default().event("change").data(
                    json!({ "last_id": newest, "count": fresh.len(), "projects": projects })
                        .to_string(),
                );
                return Some((Ok(event), (newest, current)));
            }
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::default())
}
