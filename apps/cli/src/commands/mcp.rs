use std::io::{BufRead, Write};
use std::path::Path;

use agent_runner_config::normalize_path;
use agent_runner_core::text::normalized_hash;
use agent_runner_core::{
    CompletionSource, MemoryKind, Project, Provenance, RunScope, Task, TaskStatus,
};
use agent_runner_engine::verification::{self, VerificationContext};
use agent_runner_engine::{knowledge, organizer};
use agent_runner_process::CancelFlag;
use agent_runner_store::{NewMemory, NewRequirement, Store, TaskFilter};
use serde_json::{Value, json};

use crate::app::App;
use crate::error::{CliError, CliResult};

const PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

fn schema(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required })
}

fn project_property() -> Value {
    json!({ "type": "string", "description": "Project slug, key or path. Defaults to the project containing the server's working directory." })
}

fn tools() -> Value {
    json!([
        { "name": "project_status", "description": "Identity, task counts, next actionable task and active runs of the current project.", "inputSchema": schema(json!({ "project": project_property() }), &[]) },
        { "name": "task_next", "description": "The task Agent Runner's deterministic scheduler would pick next, with acceptance criteria.", "inputSchema": schema(json!({ "project": project_property() }), &[]) },
        { "name": "task_list", "description": "Tasks with status, priority and keys. Completed and cancelled tasks are hidden unless all=true.", "inputSchema": schema(json!({ "project": project_property(), "status": { "type": "string" }, "all": { "type": "boolean" } }), &[]) },
        { "name": "task_show", "description": "One task with dependencies, verification evidence and history.", "inputSchema": schema(json!({ "project": project_property(), "key": { "type": "string" } }), &["key"]) },
        { "name": "task_start", "description": "Mark a task as being worked on in this session.", "inputSchema": schema(json!({ "project": project_property(), "key": { "type": "string" } }), &["key"]) },
        { "name": "task_block", "description": "Mark a task blocked with the reason a human must resolve.", "inputSchema": schema(json!({ "project": project_property(), "key": { "type": "string" }, "reason": { "type": "string" } }), &["key", "reason"]) },
        { "name": "task_complete", "description": "Run the project's trusted verification commands and complete the task only if they pass. Returns the failing output otherwise.", "inputSchema": schema(json!({ "project": project_property(), "key": { "type": "string" }, "summary": { "type": "string" } }), &["key"]) },
        { "name": "task_propose", "description": "Propose new work. Proposals are stored as requirements for a human to accept; they are not scheduled automatically.", "inputSchema": schema(json!({ "project": project_property(), "title": { "type": "string" }, "details": { "type": "string" } }), &["title"]) },
        { "name": "memory_search", "description": "Search the project's memories (decisions, procedures, failures, research). Uses semantic similarity when local embeddings are configured, full-text search otherwise.", "inputSchema": schema(json!({ "project": project_property(), "query": { "type": "string" }, "limit": { "type": "integer" } }), &["query"]) },
        { "name": "memory_add", "description": "Record durable project knowledge with provenance. Kinds: episodic, semantic, procedural, architectural, failure, research, project.", "inputSchema": schema(json!({ "project": project_property(), "title": { "type": "string" }, "body": { "type": "string" }, "kind": { "type": "string" }, "source": { "type": "string" } }), &["title", "body"]) },
        { "name": "context_search", "description": "Search memories, documents and tasks; returns compact references to expand with context_get.", "inputSchema": schema(json!({ "project": project_property(), "query": { "type": "string" }, "limit": { "type": "integer" } }), &["query"]) },
        { "name": "context_get", "description": "Expand a reference such as memory:12, doc:README.md, task:AR-3 or checkpoint:4.", "inputSchema": schema(json!({ "project": project_property(), "reference": { "type": "string" } }), &["reference"]) },
        { "name": "context_handoff", "description": "Compact summary of the project's current state for starting or resuming work.", "inputSchema": schema(json!({ "project": project_property() }), &[]) },
        { "name": "checkpoint_add", "description": "Record a checkpoint describing progress made in this session.", "inputSchema": schema(json!({ "project": project_property(), "summary": { "type": "string" }, "task": { "type": "string" } }), &["summary"]) }
    ])
}

fn text_result(value: &Value) -> Value {
    let text = match value {
        Value::String(text) => text.clone(),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    json!({ "content": [{ "type": "text", "text": text }], "isError": false })
}

fn error_result(message: &str) -> Value {
    json!({ "content": [{ "type": "text", "text": message }], "isError": true })
}

fn arg<'a>(args: &'a Value, name: &str) -> Option<&'a str> {
    args.get(name)
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
}

fn required<'a>(args: &'a Value, name: &str) -> CliResult<&'a str> {
    arg(args, name).ok_or_else(|| CliError::invalid(format!("missing required argument '{name}'")))
}

fn ensure_not_run_owned(task: &Task) -> CliResult<()> {
    let run_owned = task.lease_is_live(chrono::Utc::now())
        && !matches!(task.lease_owner.as_deref(), Some("agent-session" | "user"));
    if run_owned {
        return Err(CliError::invalid(format!(
            "{} is being worked on by an Agent Runner run, which verifies and records its outcome; report your result instead",
            task.key
        )));
    }
    Ok(())
}

fn resolve(app: &mut App, args: &Value, cwd: &Path) -> CliResult<Project> {
    if let Some(reference) = arg(args, "project") {
        return app.resolve_project(reference);
    }
    let path = normalize_path(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    app.store()?
        .project_containing(&path.to_string_lossy())?
        .ok_or_else(|| CliError::not_found(format!("{} is not inside a registered project; register it with `agent-runner project add`", path.display())))
}

fn call(app: &mut App, name: &str, args: &Value, cwd: &Path) -> CliResult<Value> {
    let project = resolve(app, args, cwd)?;
    let embedder = agent_runner_engine::semantic::Embedder::from_config(&app.config.memory)
        .ok()
        .flatten();
    let paths = app.paths.clone();
    let store: &mut Store = app.store()?;
    Ok(match name {
        "project_status" => {
            let tasks = store.list_tasks(project.id, &TaskFilter::default())?;
            let count = |status: TaskStatus| tasks.iter().filter(|t| t.status == status).count();
            let next = organizer::next_task(store, &project, &RunScope::default())?;
            let runs = store.list_runs(
                Some(project.id),
                &[
                    agent_runner_core::RunStatus::Running,
                    agent_runner_core::RunStatus::Waiting,
                ],
                5,
            )?;
            json!({
                "project": { "slug": project.slug, "key": project.key, "name": project.name, "mode": project.mode, "root": project.root_path, "stack": project.stack },
                "tasks": { "total": tasks.len(), "completed": count(TaskStatus::Completed), "pending": count(TaskStatus::Pending) + count(TaskStatus::Retrying), "running": count(TaskStatus::Running), "blocked": count(TaskStatus::Blocked), "failed": count(TaskStatus::Failed) },
                "next_task": next.task.map(|t| json!({ "key": t.key, "title": t.title })),
                "active_runs": runs.iter().map(|r| json!({ "id": r.id, "status": r.status, "provider": r.provider })).collect::<Vec<_>>(),
            })
        }
        "task_next" => {
            serde_json::to_value(organizer::next_task(store, &project, &RunScope::default())?)
                .unwrap_or_default()
        }
        "task_list" => {
            let all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            let statuses = match arg(args, "status") {
                Some(status) => vec![status.parse::<TaskStatus>()?],
                None => Vec::new(),
            };
            let tasks = store.list_tasks(
                project.id,
                &TaskFilter {
                    statuses: statuses.clone(),
                    ..TaskFilter::default()
                },
            )?;
            let rows: Vec<Value> = tasks
                .iter()
                .filter(|t| all || !statuses.is_empty() || !matches!(t.status, TaskStatus::Completed | TaskStatus::Cancelled))
                .map(|t| json!({ "key": t.key, "title": t.title, "status": t.status, "priority": t.priority }))
                .collect();
            json!(rows)
        }
        "task_show" => serde_json::to_value(organizer::task_view(
            store,
            &project,
            required(args, "key")?,
        )?)
        .unwrap_or_default(),
        "task_start" => {
            let task = organizer::resolve_task(store, &project, required(args, "key")?)?;
            let expiry = chrono::Utc::now() + chrono::Duration::hours(12);
            if !store.acquire_lease(task.id, "agent-session", expiry, None)? {
                return Err(CliError::invalid(format!(
                    "{} is {} or leased by a run and cannot be started",
                    task.key, task.status
                )));
            }
            json!({ "started": task.key })
        }
        "task_block" => {
            let task = organizer::resolve_task(store, &project, required(args, "key")?)?;
            let reason = required(args, "reason")?;
            ensure_not_run_owned(&task)?;
            let task = store.transition_task(
                task.id,
                TaskStatus::Blocked,
                Some(reason),
                "agent",
                None,
                None,
            )?;
            json!({ "blocked": task.key, "reason": reason })
        }
        "task_complete" => {
            let task = organizer::resolve_task(store, &project, required(args, "key")?)?;
            ensure_not_run_owned(&task)?;
            let gates = verification::trusted_commands(store, &paths, &project)?;
            if !gates.iter().any(|gate| gate.required) {
                return Err(CliError::invalid(
                    "this project has no trusted verification commands marked as required, so an agent cannot complete tasks on its own; report your result and let a human run `agent-runner task done`",
                ));
            }
            let report = verification::run_gates(
                store,
                &project,
                &gates,
                &VerificationContext {
                    task_id: Some(task.id),
                    run_id: None,
                    session_id: None,
                    workdir: None,
                },
                &CancelFlag::new(),
                |_| {},
            )?;
            if !report.passed {
                let failures: Vec<Value> = report.failures().iter().map(|g| json!({ "gate": g.name, "command": g.command, "exit_code": g.exit_code, "output": g.output_excerpt })).collect();
                return Ok(
                    json!({ "completed": false, "verification": report.summary(), "failures": failures }),
                );
            }
            let summary = arg(args, "summary")
                .map(str::to_string)
                .unwrap_or_else(|| report.summary());
            let task = if task.status == TaskStatus::Running {
                store.transition_task(
                    task.id,
                    TaskStatus::Verifying,
                    Some("verification requested by agent"),
                    "agent",
                    None,
                    None,
                )?
            } else {
                task
            };
            let done = store.transition_task(
                task.id,
                TaskStatus::Completed,
                Some(&summary),
                "agent",
                None,
                Some(CompletionSource::Verified),
            )?;
            json!({ "completed": true, "task": done.key, "verification": report.summary() })
        }
        "task_propose" => {
            let title = required(args, "title")?;
            let hash = normalized_hash(title);
            if let Some(existing) = store.requirement_by_hash(project.id, &hash)? {
                json!({ "proposed": false, "existing": existing.key })
            } else {
                let requirement = store.create_requirement(
                    project.id,
                    &NewRequirement {
                        title: title.to_string(),
                        body: arg(args, "details").map(str::to_string),
                        feature_id: None,
                        source_ref: Some("mcp".into()),
                        content_hash: hash,
                    },
                )?;
                json!({ "proposed": true, "requirement": requirement.key, "status": requirement.status })
            }
        }
        "memory_search" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(8)
                .min(50) as usize;
            let result = knowledge::search_with(
                store,
                &project,
                required(args, "query")?,
                limit,
                embedder.as_ref(),
            )?;
            let hits: Vec<Value> = result
                .hits
                .iter()
                .filter(|hit| hit.reference.starts_with("memory:"))
                .take(limit)
                .map(|hit| json!({ "reference": hit.reference, "kind": hit.kind, "title": hit.title, "snippet": hit.snippet, "similarity": hit.similarity }))
                .collect();
            json!({ "semantic": result.semantic, "note": result.note, "hits": hits })
        }
        "memory_add" => {
            let kind = arg(args, "kind")
                .unwrap_or("semantic")
                .parse::<MemoryKind>()?;
            let (memory, created) = store.add_memory(&NewMemory {
                project_id: project.id,
                kind,
                title: required(args, "title")?.to_string(),
                body: required(args, "body")?.to_string(),
                tags: Vec::new(),
                provenance: Provenance {
                    origin: "mcp".into(),
                    reference: arg(args, "source").map(str::to_string),
                    session_id: None,
                    run_id: None,
                },
                task_id: None,
            })?;
            json!({ "id": memory.id, "created": created })
        }
        "context_search" => {
            let limit = args
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(8)
                .min(50) as usize;
            let result = knowledge::search_with(
                store,
                &project,
                required(args, "query")?,
                limit,
                embedder.as_ref(),
            )?;
            json!({ "semantic": result.semantic, "note": result.note, "hits": result.hits })
        }
        "context_get" => serde_json::to_value(knowledge::expand(
            store,
            &project,
            required(args, "reference")?,
        )?)
        .unwrap_or_default(),
        "context_handoff" => Value::String(knowledge::handoff(store, &project)?),
        "checkpoint_add" => {
            let task_id = match arg(args, "task") {
                Some(key) => Some(organizer::resolve_task(store, &project, key)?.id),
                None => None,
            };
            let checkpoint = store.add_checkpoint(&agent_runner_core::Checkpoint {
                id: 0,
                project_id: project.id,
                run_id: None,
                task_id,
                session_id: None,
                summary: required(args, "summary")?.to_string(),
                git_head: agent_runner_git::Git::try_open(Path::new(&project.root_path))
                    .and_then(|git| git.head()),
                git_dirty: false,
                data: json!({ "origin": "mcp" }),
                created_at: chrono::Utc::now(),
            })?;
            json!({ "checkpoint": checkpoint.id })
        }
        other => return Err(CliError::not_found(format!("unknown tool '{other}'"))),
    })
}

pub fn handle(app: &mut App, request: &Value, cwd: &Path) -> Option<Value> {
    let id = request.get("id").cloned();
    let method = request
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let requested = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSIONS[0]);
            let version = if PROTOCOL_VERSIONS.contains(&requested) {
                requested
            } else {
                PROTOCOL_VERSIONS[0]
            };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "agent-runner", "version": env!("CARGO_PKG_VERSION") },
                "instructions": "Agent Runner keeps this project's tasks, memory and verification evidence. Call context_handoff when starting work, task_next to pick work, memory_search before repeating investigations, and task_complete to finish a task: it only succeeds when the project's verification commands pass."
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            Ok(match call(app, name, &args, cwd) {
                Ok(value) => text_result(&value),
                Err(error) => error_result(&match error.hint {
                    Some(hint) => format!("{} ({hint})", error.message),
                    None => error.message,
                }),
            })
        }
        _ if id.is_none() => return None,
        other => Err(json!({ "code": -32601, "message": format!("method not found: {other}") })),
    };
    let id = id?;
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

pub fn serve(app: &mut App) -> CliResult {
    let cwd = std::env::current_dir()?;
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(request) => handle(app, &request, &cwd),
            Err(error) => Some(
                json!({ "jsonrpc": "2.0", "id": Value::Null, "error": { "code": -32700, "message": format!("parse error: {error}") } }),
            ),
        };
        if let Some(response) = response {
            writeln!(
                stdout,
                "{}",
                serde_json::to_string(&response).unwrap_or_default()
            )?;
            stdout.flush()?;
        }
    }
    Ok(())
}
