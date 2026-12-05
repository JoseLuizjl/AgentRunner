use agent_runner_config::AppConfig;
use agent_runner_core::{
    ExecutionMode, Priority, Project, Run, RunBudget, RunScope, RunStatus, TaskStatus,
};
use agent_runner_engine::organizer::{self, TaskInput};
use agent_runner_engine::run::{self, DriveOptions, Engine, Notice, RunRequest};
use agent_runner_engine::workflows::{DesignMode, Mode};
use agent_runner_providers::AgentExecutor;
use agent_runner_providers::instructions::InstructionSettings;
use agent_runner_store::{NewTask, TaskFilter};
use serde_json::json;

use crate::app::App;
use crate::cli::{ExecutionArgs, ModeArgs, RunCommand, StartArgs};
use crate::error::{CliError, CliResult, ErrorKind};
use crate::output::{Output, Style, relative_time, table};

pub fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

fn resolve_provider(app: &App, project: &Project, explicit: Option<&str>) -> CliResult<String> {
    if let Some(provider) = explicit {
        return Ok(provider.to_string());
    }
    let config = app
        .project_config(project)
        .map(|loaded| loaded.config)
        .unwrap_or_default();
    if let Some(provider) = config
        .execution
        .provider
        .or_else(|| app.config.default_provider.clone())
    {
        return Ok(provider);
    }
    let installed: Vec<&str> = agent_runner_providers::BUILT_IN
        .iter()
        .copied()
        .filter(|name| agent_runner_providers::resolve(name, &app.config).is_ok())
        .collect();
    match installed.as_slice() {
        [only] => Ok((*only).to_string()),
        [] => Err(CliError::unavailable("no supported coding agent is installed")
            .with_hint("install Claude Code, Codex or Antigravity, or configure a command provider in config.toml")),
        many => Err(CliError::invalid(format!("choose a provider with --provider ({})", many.join(", ")))
            .with_hint("or set default_provider in config.toml or [execution] provider in the project configuration")),
    }
}

pub fn drive_options(
    config: &AppConfig,
    execution: Option<&ExecutionArgs>,
    workflow_instructions: Option<String>,
) -> DriveOptions {
    DriveOptions {
        wait_for_limits: !execution.is_some_and(|args| args.no_wait),
        fallback_providers: config.runs.fallback_providers.clone(),
        max_usage_limit_waits: config.runs.max_usage_limit_waits,
        context: config.runs.context,
        instruction_settings: InstructionSettings::from_environment(),
        workflow_instructions,
        ..DriveOptions::default()
    }
}

fn budget(config: &AppConfig, execution: &ExecutionArgs) -> RunBudget {
    RunBudget {
        max_iterations: (config.runs.max_iterations > 0).then_some(config.runs.max_iterations),
        max_tasks: None,
        max_minutes: None,
        max_consecutive_no_progress: config.runs.max_consecutive_no_progress,
        session_timeout_minutes: execution
            .session_timeout
            .unwrap_or(config.runs.session_timeout_minutes),
    }
}

pub fn render_notice(notice: &Notice, style: &Style) -> String {
    match notice {
        Notice::RunStarted { run_id, provider } => format!(
            "{} run {} with {provider}",
            style.bold("Started"),
            short(run_id)
        ),
        Notice::TaskStarted {
            key,
            title,
            attempt,
            provider,
        } => {
            let retry = if *attempt > 1 {
                format!(" (attempt {attempt})")
            } else {
                String::new()
            };
            format!(
                "\n{} {} {}{} {}",
                style.bold("->"),
                style.bold(key),
                title,
                retry,
                style.dim(&format!("[{provider}]"))
            )
        }
        Notice::Agent { summary } => format!("   {}", style.dim(summary)),
        Notice::Gate {
            name,
            passed,
            duration_ms,
        } => {
            let state = if *passed {
                style.green("passed")
            } else {
                style.red("failed")
            };
            format!(
                "   {name} {state} {}",
                style.dim(&format!("({:.1}s)", *duration_ms as f64 / 1000.0))
            )
        }
        Notice::TaskCompleted {
            key,
            source,
            summary,
        } => format!(
            "{} {key} {}{}",
            style.green("done"),
            style.dim(&format!("({source})")),
            summary
                .as_ref()
                .map(|s| format!(" {s}"))
                .unwrap_or_default()
        ),
        Notice::TaskRetry {
            key,
            reason,
            exhausted,
        } => {
            let label = if *exhausted {
                style.red("failed")
            } else {
                style.yellow("retry")
            };
            format!("{label} {key}: {reason}")
        }
        Notice::TaskBlocked { key, reason } => format!("{} {key}: {reason}", style.red("blocked")),
        Notice::TaskContinued {
            key,
            reason,
            session,
            limit,
        } => format!(
            "{} {key} in session {session}/{limit}: {reason}",
            style.yellow("continuing")
        ),
        Notice::Waiting {
            until,
            reason,
            detached,
        } => {
            let tail = if *detached {
                "; the daemon will resume it"
            } else {
                "; press Ctrl+C to leave it waiting"
            };
            format!(
                "{} until {} ({reason}){tail}",
                style.yellow("waiting"),
                until.format("%Y-%m-%d %H:%M UTC")
            )
        }
        Notice::ProviderSwitched { from, to } => {
            format!("{} provider {from} -> {to}", style.yellow("switched"))
        }
        Notice::Info { message } => style.dim(message),
    }
}

pub fn executor_factory(
    config: AppConfig,
) -> impl Fn(&str) -> Result<Box<dyn AgentExecutor>, String> {
    move |name: &str| {
        agent_runner_providers::resolve(name, &config)
            .map(|agent| Box::new(agent) as Box<dyn AgentExecutor>)
            .map_err(|error| error.to_string())
    }
}

pub fn drive_run(app: &mut App, run_id: &str, options: &DriveOptions) -> CliResult<Run> {
    let out: Output = app.out;
    let style = out.style();
    let factory = executor_factory(app.config.clone());
    let paths = app.paths.clone();
    let mut notify = |notice: &Notice| {
        if out.format == crate::output::Format::Human {
            println!("{}", render_notice(notice, &style));
        }
    };
    let store = app.store()?;
    let mut engine = Engine {
        store,
        paths: &paths,
        executors: &factory,
        notify: &mut notify,
    };
    Ok(run::drive(&mut engine, run_id, options)?)
}

fn spawn_worker(app: &App, run_id: &str) -> CliResult<std::path::PathBuf> {
    let program = std::env::current_exe()?;
    let log = app
        .paths
        .logs_dir()
        .join(format!("run-{}.log", short(run_id)));
    agent_runner_process::spawn_detached(
        &program,
        &["run".to_string(), "execute".to_string(), run_id.to_string()],
        &log,
    )?;
    Ok(log)
}

fn finish_report(app: &mut App, run: &Run) -> CliResult {
    if run.status == RunStatus::Waiting {
        match crate::commands::daemon::ensure_running(app) {
            Ok(Some(pid)) => app.out.progress(&format!("Started the daemon (pid {pid}) to resume this run when the provider is available again.")),
            Ok(None) => {}
            Err(error) => app.out.progress(&format!("The run is waiting, but the daemon could not be started: {}", error.message)),
        }
    }
    let tasks = app
        .store()?
        .list_tasks(run.project_id, &TaskFilter::default())?;
    let open = tasks.iter().filter(|t| !t.status.is_terminal()).count();
    app.out
        .emit(&json!({ "run": run, "open_tasks": open }), |style| {
            let reason = run.exit_reason.map(|r| r.to_string()).unwrap_or_default();
            format!(
                "\n{} run {} {} ({reason}) · {} session(s) · {} task(s) completed · {open} open",
                style.bold("Finished"),
                short(&run.id),
                style.status(run.status.as_str()),
                run.iterations,
                run.tasks_completed
            )
        });
    match run.status {
        RunStatus::Failed => Err(CliError::failure(format!(
            "run ended: {}",
            run.exit_reason.map(|r| r.to_string()).unwrap_or_default()
        ))),
        _ => Ok(()),
    }
}

fn launch(
    app: &mut App,
    project: &Project,
    request: RunRequest,
    execution: &ExecutionArgs,
    instructions: Option<String>,
) -> CliResult {
    let created = run::create_run(app.store()?, project, &request)?;
    if let Some(text) = &instructions {
        app.store()?.add_event(&agent_runner_store::NewEvent {
            project_id: Some(project.id),
            run_id: Some(created.id.clone()),
            kind: "run.workflow".into(),
            message: request.workflow.clone(),
            payload: json!({ "instructions": text }),
            ..Default::default()
        })?;
    }
    if execution.detach {
        let log = spawn_worker(app, &created.id)?;
        app.out.emit(&json!({ "run": created, "log": log }), |style| {
            format!(
                "{} run {} in the background with {}.\nFollow it with `agent-runner status`; stop it with `agent-runner stop {}`.\nWorker log: {}",
                style.green("Started"),
                short(&created.id),
                request.provider,
                short(&created.id),
                log.display()
            )
        });
        return Ok(());
    }
    let options = drive_options(&app.config, Some(execution), instructions);
    let finished = drive_run(app, &created.id, &options)?;
    finish_report(app, &finished)
}

/// `--run-mode`, then the project's `execution.mode`, then `runs.mode`, then `fallback`. Managed runs
/// are refused here when they couldn't pass verification, instead of failing in the background.
fn execution_mode(
    app: &mut App,
    project: &Project,
    chosen: Option<&str>,
    fallback: ExecutionMode,
) -> CliResult<ExecutionMode> {
    let mode = match chosen {
        Some(value) => value.parse::<ExecutionMode>().map_err(|_| {
            CliError::invalid(format!(
                "unknown run mode '{value}' (native, task or managed)"
            ))
        })?,
        None => app
            .project_config(project)?
            .config
            .execution
            .mode
            .or(app.config.runs.mode)
            .unwrap_or(fallback),
    };
    if mode == ExecutionMode::Managed {
        let paths = app.paths.clone();
        let gates =
            agent_runner_engine::verification::trusted_commands(app.store()?, &paths, project)?;
        if !gates.iter().any(|gate| gate.required) {
            return Err(CliError::invalid(run::MANAGED_NEEDS_GATES));
        }
    }
    Ok(mode)
}

pub fn start(app: &mut App, args: StartArgs) -> CliResult {
    let project = app.project()?;
    let mode = execution_mode(
        app,
        &project,
        args.execution.run_mode.as_deref(),
        ExecutionMode::Task,
    )?;
    let provider = resolve_provider(app, &project, args.execution.provider.as_deref())?;
    agent_runner_providers::resolve(&provider, &app.config)
        .map_err(|error| CliError::unavailable(error.to_string()))?;
    let scope = RunScope {
        task_keys: args.tasks.iter().map(|k| k.to_ascii_uppercase()).collect(),
        milestone_key: args.milestone.clone(),
        labels: args.labels.clone(),
        worktree_slot: (args.isolate || args.parallel.is_some() || args.branch.is_some())
            .then_some(1),
        target_branch: args.branch.clone(),
    };
    let next = organizer::next_task(app.store()?, &project, &scope)?;
    if next.task.is_none() && next.next_wake.is_none() {
        return Err(CliError::new(
            ErrorKind::NotFound,
            format!("nothing to run: {}", next.reason),
        )
        .with_hint("add tasks with `agent-runner task add` or reopen blocked ones"));
    }
    let mut budget = budget(&app.config, &args.execution);
    if let Some(max) = args.max_iterations {
        budget.max_iterations = Some(max);
    }
    budget.max_tasks = args.max_tasks;
    budget.max_minutes = args.max_minutes;
    let request = RunRequest {
        provider,
        scope,
        budget,
        workflow: "default".into(),
        mode,
        allow_provider_fallback: args.fallback || app.config.runs.allow_provider_fallback,
    };
    let mut request = request;
    if request.scope.worktree_slot.is_some() && request.scope.target_branch.is_none() {
        request.scope.target_branch = Some(run::resolve_target_branch(
            app.store()?,
            &project,
            &request.scope,
        )?);
    }
    if let Some(count) = args.parallel {
        let mut started = Vec::new();
        for slot in 1..=count {
            let mut request = request.clone();
            request.scope.worktree_slot = Some(slot);
            let created = run::create_run(app.store()?, &project, &request)?;
            let log = spawn_worker(app, &created.id)?;
            started.push(json!({ "run": created, "log": log }));
        }
        app.out.emit(&json!({ "runs": started }), |style| {
            let ids: Vec<String> = started
                .iter()
                .filter_map(|item| item["run"]["id"].as_str().map(|id| short(id).to_string()))
                .collect();
            format!(
                "{} {count} isolated runs in the background with {}: {}.
Verified tasks are committed to {}; follow them with `agent-runner status`.",
                style.green("Started"),
                request.provider,
                ids.join(", "),
                request.scope.target_branch.as_deref().unwrap_or_default()
            )
        });
        return Ok(());
    }
    if args.queue {
        let queued = run::create_run(app.store()?, &project, &request)?;
        let daemon = crate::commands::daemon::running_daemon(&app.paths);
        app.out.emit(
            &json!({ "run": queued, "daemon_running": daemon.is_some() }),
            |style| {
                let hint = if daemon.is_some() {
                    "the daemon will start it shortly"
                } else {
                    "start the daemon with `agent-runner daemon start` to execute it"
                };
                format!(
                    "{} run {}; {hint}",
                    style.green("Queued"),
                    short(&queued.id)
                )
            },
        );
        return Ok(());
    }
    launch(app, &project, request, &args.execution, None)
}

pub struct RequestKind {
    pub name: String,
    pub kind: agent_runner_core::TaskKind,
    pub changes_code: bool,
    pub instructions: String,
}

pub fn mode(app: &mut App, mode: Mode, args: ModeArgs, design: Option<String>) -> CliResult {
    let design_mode = match design.as_deref() {
        Some(value) => Some(DesignMode::parse(value).ok_or_else(|| {
            CliError::invalid(format!(
                "unknown design mode '{value}' (audit, redesign, implement, validate)"
            ))
        })?),
        None => None,
    };
    single_request(
        app,
        RequestKind {
            name: mode.name().to_string(),
            kind: mode.task_kind(),
            changes_code: mode.changes_code(),
            instructions: mode.instructions(design_mode),
        },
        args,
    )
}

pub fn single_request(app: &mut App, request_kind: RequestKind, args: ModeArgs) -> CliResult {
    let project = app.project()?;
    let mode = if args.no_run {
        ExecutionMode::Native
    } else {
        execution_mode(
            app,
            &project,
            args.execution.run_mode.as_deref(),
            ExecutionMode::Native,
        )?
    };
    let mut task = NewTask::titled(args.request.trim());
    task.kind = request_kind.kind;
    task.priority = args.priority.parse::<Priority>()?;
    task.labels = vec![request_kind.name.clone()];
    task.acceptance_criteria = args.acceptance.clone();
    if !request_kind.changes_code {
        task.acceptance_criteria.push(
            "Findings are reported with evidence and follow-up proposals; no code is changed"
                .into(),
        );
    }
    let created = organizer::create_task(
        app.store()?,
        &project,
        TaskInput {
            task: Some(task),
            ..TaskInput::default()
        },
    )?;
    if args.no_run {
        app.out.emit(&created, |style| {
            format!(
                "{} {} {}",
                style.green("Created"),
                created.key,
                created.title
            )
        });
        return Ok(());
    }
    let provider = resolve_provider(app, &project, args.execution.provider.as_deref())?;
    agent_runner_providers::resolve(&provider, &app.config)
        .map_err(|error| CliError::unavailable(error.to_string()))?;
    let budget = budget(&app.config, &args.execution);
    let request = RunRequest {
        provider,
        scope: RunScope {
            task_keys: vec![created.key.clone()],
            ..RunScope::default()
        },
        budget,
        workflow: request_kind.name.clone(),
        mode,
        allow_provider_fallback: app.config.runs.allow_provider_fallback,
    };
    app.out
        .progress(&format!("Created {} {}", created.key, created.title));
    launch(
        app,
        &project,
        request,
        &args.execution,
        Some(request_kind.instructions),
    )
}

fn select_run(app: &mut App, reference: Option<String>, statuses: &[RunStatus]) -> CliResult<Run> {
    if let Some(reference) = reference {
        return Ok(app.store()?.run(&reference)?);
    }
    let project = app.project()?;
    app.store()?
        .list_runs(Some(project.id), statuses, 1)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            CliError::not_found(format!(
                "no {} run for {}",
                statuses
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join("/"),
                project.slug
            ))
        })
}

pub fn stop(app: &mut App, reference: Option<String>) -> CliResult {
    let run = select_run(
        app,
        reference,
        &[
            RunStatus::Running,
            RunStatus::Waiting,
            RunStatus::Queued,
            RunStatus::Paused,
            RunStatus::Interrupted,
        ],
    )?;
    let updated = app.store()?.request_run_stop(&run.id)?;
    app.out.emit(&updated, |style| match updated.status {
        RunStatus::Running => format!(
            "{} for run {}; the current agent session will be cancelled",
            style.yellow("Stop requested"),
            short(&updated.id)
        ),
        _ => format!("{} run {}", style.green("Stopped"), short(&updated.id)),
    });
    Ok(())
}

pub fn pause(app: &mut App, reference: Option<String>) -> CliResult {
    let run = select_run(
        app,
        reference,
        &[
            RunStatus::Running,
            RunStatus::Waiting,
            RunStatus::Queued,
            RunStatus::Interrupted,
        ],
    )?;
    let updated = app.store()?.request_run_pause(&run.id)?;
    app.out.emit(&updated, |style| match updated.status {
        RunStatus::Paused => format!("{} run {}", style.yellow("Paused"), short(&updated.id)),
        _ => format!(
            "Run {} will pause after its current task",
            short(&updated.id)
        ),
    });
    Ok(())
}

pub fn resume(app: &mut App, reference: Option<String>, detach: bool) -> CliResult {
    let run = select_run(
        app,
        reference,
        &[
            RunStatus::Paused,
            RunStatus::Waiting,
            RunStatus::Interrupted,
            RunStatus::Queued,
        ],
    )?;
    if !run.status.is_resumable() {
        return Err(CliError::invalid(format!(
            "run {} is {} and cannot be resumed",
            short(&run.id),
            run.status
        )));
    }
    app.store()?
        .set_provider_state(&run.provider, "available", None, None, false)?;
    let queued = app.store()?.queue_run(&run.id)?;
    let instructions = workflow_instructions(app, &queued)?;
    if detach {
        let log = spawn_worker(app, &queued.id)?;
        app.out
            .emit(&json!({ "run": queued, "log": log }), |style| {
                format!(
                    "{} run {} in the background",
                    style.green("Resumed"),
                    short(&queued.id)
                )
            });
        return Ok(());
    }
    let options = drive_options(&app.config, None, instructions);
    let finished = drive_run(app, &queued.id, &options)?;
    finish_report(app, &finished)
}

pub fn workflow_instructions(app: &mut App, run: &Run) -> CliResult<Option<String>> {
    let events = app
        .store()?
        .recent_events(Some(run.project_id), Some(&run.id), 500)?;
    Ok(events
        .into_iter()
        .find(|event| event.kind == "run.workflow")
        .and_then(|event| {
            event
                .payload
                .get("instructions")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        }))
}

fn current_task(app: &mut App, run: &Run) -> CliResult<Option<String>> {
    if run.status != RunStatus::Running {
        return Ok(None);
    }
    let events = app
        .store()?
        .recent_events(Some(run.project_id), Some(&run.id), 50)?;
    Ok(events
        .iter()
        .rev()
        .find(|event| event.kind == "task.started")
        .map(|event| event.message.clone()))
}

pub fn status(app: &mut App, all: bool, compact: bool) -> CliResult {
    let projects = if all {
        app.store()?.list_projects()?
    } else {
        vec![app.project()?]
    };
    let mut entries = Vec::new();
    for project in projects {
        let runs = app.store()?.list_runs(Some(project.id), &[], 5)?;
        let tasks = app
            .store()?
            .list_tasks(project.id, &TaskFilter::default())?;
        let count = |status: TaskStatus| tasks.iter().filter(|t| t.status == status).count();
        let active: Vec<Run> = runs
            .iter()
            .filter(|r| !r.status.is_finished())
            .cloned()
            .collect();
        let mut run_entries = Vec::new();
        for run in active
            .iter()
            .chain(runs.iter().filter(|r| r.status.is_finished()).take(1))
        {
            let current = current_task(app, run)?;
            run_entries.push(json!({ "run": run, "current": current }));
        }
        entries.push(json!({
            "project": project.slug,
            "tasks": { "total": tasks.len(), "completed": count(TaskStatus::Completed), "running": count(TaskStatus::Running) + count(TaskStatus::Verifying), "blocked": count(TaskStatus::Blocked), "failed": count(TaskStatus::Failed), "pending": count(TaskStatus::Pending) + count(TaskStatus::Retrying) },
            "runs": run_entries,
        }));
    }
    app.out.emit(&entries, |style| {
        let mut lines = Vec::new();
        for entry in &entries {
            let tasks = &entry["tasks"];
            let summary = format!(
                "{}/{} done · {} open · {} blocked · {} failed",
                tasks["completed"],
                tasks["total"],
                tasks["pending"],
                tasks["blocked"],
                tasks["failed"]
            );
            let runs = entry["runs"].as_array().cloned().unwrap_or_default();
            let active = runs.iter().find(|r| {
                r["run"]["status"] != "completed"
                    && r["run"]["status"] != "stopped"
                    && r["run"]["status"] != "failed"
            });
            if compact {
                let state = active
                    .map(|r| {
                        format!(
                            "{} {}",
                            r["run"]["status"].as_str().unwrap_or(""),
                            r["current"].as_str().unwrap_or("")
                        )
                    })
                    .unwrap_or_else(|| "idle".into());
                lines.push(format!(
                    "{:<20} {:<40} {}",
                    entry["project"].as_str().unwrap_or(""),
                    state.trim(),
                    style.dim(&summary)
                ));
                continue;
            }
            lines.push(format!(
                "{} {}",
                style.bold(entry["project"].as_str().unwrap_or("")),
                style.dim(&summary)
            ));
            if runs.is_empty() {
                lines.push(style.dim("  no runs yet; start one with `agent-runner start`"));
            }
            for item in &runs {
                let run: Run = match serde_json::from_value(item["run"].clone()) {
                    Ok(run) => run,
                    Err(_) => continue,
                };
                let mut line = format!(
                    "  run {} {} via {} · {} session(s) finished, {} task(s) completed",
                    short(&run.id),
                    style.status(run.status.as_str()),
                    run.provider,
                    run.iterations,
                    run.tasks_completed
                );
                if let Some(current) = item["current"].as_str() {
                    line.push_str(&format!("\n    working on {current}"));
                }
                if let (Some(at), Some(reason)) = (run.resume_at, &run.wait_reason) {
                    line.push_str(&format!(
                        "\n    waiting until {} ({reason})",
                        at.format("%Y-%m-%d %H:%M UTC")
                    ));
                }
                if let Some(beat) = run
                    .heartbeat_at
                    .filter(|_| run.status == RunStatus::Running)
                {
                    line.push_str(&format!("\n    heartbeat {}", relative_time(beat)));
                }
                if let Some(reason) = run
                    .exit_reason
                    .filter(|_| run.status.is_finished() || run.status == RunStatus::Paused)
                {
                    line.push_str(&style.dim(&format!(" · {reason}")));
                }
                lines.push(line);
            }
        }
        lines.join("\n")
    });
    Ok(())
}

pub fn run_command(app: &mut App, command: RunCommand) -> CliResult {
    match command {
        RunCommand::List { all, limit } => {
            let project_id = if all { None } else { Some(app.project()?.id) };
            let runs = app.store()?.list_runs(project_id, &[], limit)?;
            app.out.emit(&runs, |style| {
                if runs.is_empty() {
                    return "No runs.".to_string();
                }
                let rows: Vec<Vec<String>> = runs
                    .iter()
                    .map(|run| {
                        vec![
                            short(&run.id).to_string(),
                            style.status(run.status.as_str()),
                            run.provider.clone(),
                            run.workflow.clone(),
                            format!("{}/{}", run.tasks_completed, run.iterations),
                            run.exit_reason.map(|r| r.to_string()).unwrap_or_default(),
                            relative_time(run.created_at),
                        ]
                    })
                    .collect();
                table(
                    &[
                        "run",
                        "status",
                        "provider",
                        "workflow",
                        "done/sessions",
                        "exit",
                        "created",
                    ],
                    &rows,
                    style,
                )
            });
            Ok(())
        }
        RunCommand::Show { id } => {
            let run = app.store()?.run(&id)?;
            let events = app
                .store()?
                .recent_events(Some(run.project_id), Some(&run.id), 60)?;
            app.out
                .emit(&json!({ "run": run, "events": events }), |style| {
                    let mut lines = vec![format!(
                        "{} {} {} via {} · workflow {} · {} mode",
                        style.bold("run"),
                        run.id,
                        style.status(run.status.as_str()),
                        run.provider,
                        run.workflow,
                        run.mode
                    )];
                    lines.push(format!(
                        "{} sessions · {} tasks completed · created {}",
                        run.iterations,
                        run.tasks_completed,
                        relative_time(run.created_at)
                    ));
                    if let Some(reason) = run.exit_reason {
                        lines.push(format!("exit: {reason}"));
                    }
                    lines.push(String::new());
                    for event in &events {
                        lines.push(format!(
                            "{} {:<18} {}",
                            style.dim(&event.created_at.format("%H:%M:%S").to_string()),
                            event.kind,
                            event.message
                        ));
                    }
                    lines.join("\n")
                });
            Ok(())
        }
        RunCommand::Execute { id } => {
            let run = app.store()?.run(&id)?;
            let instructions = workflow_instructions(app, &run)?;
            let options = drive_options(&app.config, None, instructions);
            let finished = drive_run(app, &run.id, &options)?;
            finish_report(app, &finished)
        }
    }
}
