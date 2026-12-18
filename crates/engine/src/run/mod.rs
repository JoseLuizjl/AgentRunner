mod prompt;
mod supervisor;

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use agent_runner_config::{AppPaths, ContextLevel, ProjectConfig, VerificationCommand};
use agent_runner_core::text::{excerpt, normalized_hash, redact_secrets};
use agent_runner_core::{
    BlockerKind, Checkpoint, CompletionSource, ExecutionMode, ExitReason, MemoryKind, Project,
    Provenance, Run, RunBudget, RunScope, RunStatus, SessionOrigin, SessionStatus, Task, TaskKind,
    TaskStatus,
};
use agent_runner_git::Git;
use agent_runner_process::CancelFlag;
use agent_runner_providers::instructions::InstructionSettings;
use agent_runner_providers::{
    AgentExecutor, ExecutionOutcome, ExecutionRequest, Failure, FailureKind, ProviderEvent,
};
use agent_runner_store::{
    NewEvent, NewMemory, NewRequirement, NewRun, NewSession, SessionOutcome, Store,
};
use chrono::{DateTime, Utc};
use serde::Serialize;

pub use prompt::{PromptInputs, build_task_prompt};
pub use supervisor::{STALE_AFTER, Supervisor};

use crate::context::{self, DEFAULT_BUDGET_TOKENS};
use crate::instructions::ProviderInstructions;
use crate::isolation::{self, Integration};
use crate::organizer;
use crate::report::{ReportedStatus, parse_report};
use crate::review::{Verdict, build_review_prompt, parse_review};
use crate::verification::{self, VerificationContext};
use crate::{EngineError, EngineResult};

pub type ExecutorFactory<'a> = dyn Fn(&str) -> Result<Box<dyn AgentExecutor>, String> + 'a;

#[derive(Debug, Clone)]
pub struct RunRequest {
    pub provider: String,
    pub scope: RunScope,
    pub budget: RunBudget,
    pub workflow: String,
    pub mode: ExecutionMode,
    pub allow_provider_fallback: bool,
}

#[derive(Debug, Clone)]
pub struct DriveOptions {
    pub wait_for_limits: bool,
    pub max_foreground_wait: chrono::Duration,
    pub fallback_providers: Vec<String>,
    pub max_usage_limit_waits: u32,
    pub context_budget_tokens: usize,
    pub context: ContextLevel,
    /// The user's provider settings that change which instruction files a provider reads.
    pub instruction_settings: InstructionSettings,
    pub workflow_instructions: Option<String>,
    pub retry_base: chrono::Duration,
}

impl Default for DriveOptions {
    fn default() -> Self {
        DriveOptions {
            wait_for_limits: true,
            max_foreground_wait: chrono::Duration::hours(6),
            fallback_providers: Vec::new(),
            max_usage_limit_waits: 6,
            context_budget_tokens: DEFAULT_BUDGET_TOKENS,
            context: ContextLevel::Standard,
            instruction_settings: InstructionSettings::default(),
            workflow_instructions: None,
            retry_base: chrono::Duration::seconds(30),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "notice", rename_all = "snake_case")]
pub enum Notice {
    RunStarted {
        run_id: String,
        provider: String,
    },
    TaskStarted {
        key: String,
        title: String,
        attempt: u32,
        provider: String,
    },
    Agent {
        summary: String,
    },
    Gate {
        name: String,
        passed: bool,
        duration_ms: u64,
    },
    TaskCompleted {
        key: String,
        source: CompletionSource,
        summary: Option<String>,
    },
    TaskRetry {
        key: String,
        reason: String,
        exhausted: bool,
    },
    TaskBlocked {
        key: String,
        reason: String,
    },
    TaskContinued {
        key: String,
        reason: String,
        session: u32,
        limit: u32,
    },
    Waiting {
        until: DateTime<Utc>,
        reason: String,
        detached: bool,
    },
    ProviderSwitched {
        from: String,
        to: String,
    },
    Info {
        message: String,
    },
}

pub struct Engine<'a> {
    pub store: &'a mut Store,
    pub paths: &'a AppPaths,
    pub executors: &'a ExecutorFactory<'a>,
    pub notify: &'a mut dyn FnMut(&Notice),
}

enum Iteration {
    Completed,
    Continued,
    Attempted,
    Blocked {
        progressed: bool,
        kind: BlockerKind,
        reason: String,
    },
    Skipped,
    Transient(Failure),
    Stop,
    Fatal(RunStatus, ExitReason, String),
}

enum WaitResult {
    Elapsed,
    Stopped,
    Paused,
}

pub const MANAGED_NEEDS_GATES: &str = "managed runs need at least one required, approved verification command; add one with `agent-runner project config --edit` or choose another mode";

pub fn create_run(store: &mut Store, project: &Project, request: &RunRequest) -> EngineResult<Run> {
    if project.state == agent_runner_core::ProjectState::Archived {
        return Err(EngineError::Invalid(format!(
            "{} is archived; restore it with `agent-runner project restore {}` to run tasks",
            project.slug, project.slug
        )));
    }
    Ok(store.create_run(&NewRun {
        project_id: project.id,
        provider: request.provider.clone(),
        workflow: request.workflow.clone(),
        mode: request.mode,
        scope: request.scope.clone(),
        budget: request.budget.clone(),
        allow_provider_fallback: request.allow_provider_fallback,
        status: RunStatus::Queued,
    })?)
}

pub fn recover_stale_runs(store: &mut Store) -> EngineResult<Vec<Run>> {
    recover_runs_stale_before(store, Utc::now() - STALE_AFTER)
}

fn recover_runs_stale_before(
    store: &mut Store,
    stale_before: DateTime<Utc>,
) -> EngineResult<Vec<Run>> {
    let stale = store.mark_stale_runs_interrupted(stale_before)?;
    store.interrupt_orphaned_sessions()?;
    for run in &stale {
        let released = store.release_leases_owned_by(&run.id)?;
        store.interrupt_open_sessions(&run.id)?;
        store.add_event(&NewEvent {
            project_id: Some(run.project_id),
            run_id: Some(run.id.clone()),
            kind: "run.interrupted".into(),
            message: format!(
                "run stopped responding; {} task lease(s) released for recovery",
                released.len()
            ),
            ..NewEvent::default()
        })?;
    }
    Ok(stale)
}

fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

fn jitter_fraction() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    (f64::from(nanos % 1000) / 1000.0) * 0.4 - 0.2
}

pub fn limit_backoff(waits: u32) -> chrono::Duration {
    let base = 5.0 * 60.0 * 2f64.powi(waits.min(5) as i32);
    let capped = base.min(2.0 * 3600.0);
    chrono::Duration::seconds((capped * (1.0 + jitter_fraction())) as i64)
}

pub fn retry_cooldown(base: chrono::Duration, attempts: u32) -> chrono::Duration {
    let scaled = base * (1i32 << attempts.saturating_sub(1).min(5));
    scaled.min(chrono::Duration::minutes(10))
}

/// Chooses the branch an isolated run integrates into, named after the run's scope and the
/// repository's branch conventions.
pub fn resolve_target_branch(
    store: &Store,
    project: &Project,
    scope: &RunScope,
) -> EngineResult<String> {
    if let Some(branch) = &scope.target_branch {
        return Ok(branch.clone());
    }
    let (kind, title) = if let Some(key) = &scope.milestone_key {
        let milestone = store.milestone_by_key(project.id, key)?;
        ("feat", milestone.title)
    } else if let [key] = scope.task_keys.as_slice() {
        let task = store.task_by_key(project.id, key)?;
        (commit_prefix(task.kind), task.title)
    } else {
        ("feat", format!("{} roadmap", project.slug))
    };
    let earlier: Vec<String> = store
        .list_runs(Some(project.id), &[], usize::MAX)?
        .into_iter()
        .filter_map(|run| run.scope.target_branch)
        .collect();
    isolation::choose_target_branch(project, kind, &title, &earlier)
}

const DOCUMENTATION_EXTENSIONS: &[&str] = &[
    "md", "markdown", "mdx", "rst", "adoc", "txt", "png", "jpg", "jpeg", "gif", "svg", "webp",
];

/// Changes to these files can't break a build or a test suite, so build and test gates are
/// skipped when a session touched nothing else.
fn is_documentation(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with("cmakelists.txt") || lower.ends_with("requirements.txt") {
        return false;
    }
    Path::new(&lower)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| DOCUMENTATION_EXTENSIONS.contains(&ext))
}

fn commit_prefix(kind: TaskKind) -> &'static str {
    match kind {
        TaskKind::Bug => "fix",
        TaskKind::Refactor | TaskKind::Debt => "refactor",
        TaskKind::Docs => "docs",
        TaskKind::Test => "test",
        TaskKind::Chore | TaskKind::Research => "chore",
        _ => "feat",
    }
}

#[allow(clippy::too_many_arguments)]
fn event(
    store: &mut Store,
    project: &Project,
    run_id: &str,
    task: Option<&Task>,
    session: Option<&str>,
    kind: &str,
    message: String,
    payload: serde_json::Value,
) {
    let _ = store.add_event(&NewEvent {
        project_id: Some(project.id),
        run_id: Some(run_id.to_string()),
        session_id: session.map(str::to_string),
        task_id: task.map(|t| t.id),
        kind: kind.to_string(),
        message,
        payload,
    });
}

fn wait_until(
    store: &mut Store,
    run_id: &str,
    until: DateTime<Utc>,
    cancel: &CancelFlag,
) -> EngineResult<WaitResult> {
    let mut last_check = Instant::now() - Duration::from_secs(10);
    while Utc::now() < until {
        if cancel.is_cancelled() {
            return Ok(WaitResult::Stopped);
        }
        if last_check.elapsed() >= Duration::from_secs(2) {
            let run = store.run(run_id)?;
            if run.stop_requested {
                return Ok(WaitResult::Stopped);
            }
            if run.pause_requested {
                return Ok(WaitResult::Paused);
            }
            last_check = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(WaitResult::Elapsed)
}

pub fn drive(engine: &mut Engine<'_>, run_id: &str, options: &DriveOptions) -> EngineResult<Run> {
    recover_stale_runs(engine.store)?;
    let run = engine.store.run(run_id)?;
    let run_id = run.id.clone();
    if !engine
        .store
        .claim_run(&run_id, std::process::id(), Utc::now() - STALE_AFTER)?
    {
        return Err(EngineError::Invalid(format!(
            "run {} is {} and cannot be started{}",
            short(&run_id),
            run.status,
            if run.status == RunStatus::Running {
                " (another process is executing it)"
            } else {
                ""
            }
        )));
    }
    engine.store.release_leases_owned_by(&run_id)?;
    let project = engine.store.project(run.project_id)?;
    engine
        .store
        .reclaim_expired_leases(Some(project.id), Utc::now())?;
    let cancel = CancelFlag::new();
    let supervisor = engine
        .store
        .path()
        .map(|path| Supervisor::start(path.to_path_buf(), run_id.clone(), cancel.clone()));
    event(
        engine.store,
        &project,
        &run_id,
        None,
        None,
        "run.started",
        format!("run started with {}", run.provider),
        serde_json::json!({ "provider": run.provider }),
    );
    (engine.notify)(&Notice::RunStarted {
        run_id: run_id.clone(),
        provider: run.provider.clone(),
    });
    let slot_guard = match run.scope.worktree_slot {
        Some(preferred) => {
            let store_path = engine.store.path().map(Path::to_path_buf);
            let guard = isolation::SlotGuard::acquire(
                engine.paths,
                &project,
                &run_id,
                preferred,
                |holder| {
                    store_path
                        .as_deref()
                        .and_then(|path| Store::open(path).ok())
                        .and_then(|store| store.run(holder).ok())
                        .is_some_and(|other| other.status == RunStatus::Running)
                },
            );
            match guard {
                Ok(guard) => {
                    let mut scope = run.scope.clone();
                    scope.worktree_slot = Some(guard.slot);
                    match resolve_target_branch(engine.store, &project, &scope) {
                        Ok(branch) => scope.target_branch = Some(branch),
                        Err(error) => {
                            drop(guard);
                            drop(supervisor);
                            engine.store.release_leases_owned_by(&run_id)?;
                            let finished = engine.store.finish_run(
                                &run_id,
                                RunStatus::Failed,
                                ExitReason::Error,
                            )?;
                            (engine.notify)(&Notice::Info {
                                message: format!("could not choose a branch for the run: {error}"),
                            });
                            return Ok(finished);
                        }
                    }
                    engine.store.set_run_scope(&run_id, &scope)?;
                    Some(guard)
                }
                Err(error) => {
                    drop(supervisor);
                    engine.store.release_leases_owned_by(&run_id)?;
                    let finished =
                        engine
                            .store
                            .finish_run(&run_id, RunStatus::Failed, ExitReason::Error)?;
                    (engine.notify)(&Notice::Info {
                        message: error.to_string(),
                    });
                    return Ok(finished);
                }
            }
        }
        None => None,
    };
    let result = run_loop(
        engine,
        &project,
        &run_id,
        options,
        &cancel,
        supervisor.as_ref(),
    );
    drop(slot_guard);
    drop(supervisor);
    engine.store.release_leases_owned_by(&run_id)?;
    let (status, reason, message) = match result {
        Ok(exit) => exit,
        Err(error) => (RunStatus::Failed, ExitReason::Error, error.to_string()),
    };
    let finished = engine.store.finish_run(&run_id, status, reason)?;
    event(
        engine.store,
        &project,
        &run_id,
        None,
        None,
        "run.finished",
        message.clone(),
        serde_json::json!({ "status": status, "reason": reason }),
    );
    (engine.notify)(&Notice::Info { message });
    Ok(finished)
}

fn run_loop(
    engine: &mut Engine<'_>,
    project: &Project,
    run_id: &str,
    options: &DriveOptions,
    cancel: &CancelFlag,
    supervisor: Option<&Supervisor>,
) -> EngineResult<(RunStatus, ExitReason, String)> {
    let started = Instant::now();
    let mut usage_waits = 0u32;
    let mut last_shared_blocker: Option<BlockerKind> = None;
    loop {
        let run = engine.store.run(run_id)?;
        if run.stop_requested || cancel.is_cancelled() {
            return Ok((
                RunStatus::Stopped,
                ExitReason::StopRequested,
                "run stopped on request".into(),
            ));
        }
        if run.pause_requested {
            return Ok((
                RunStatus::Paused,
                ExitReason::PauseRequested,
                "run paused; resume with `agent-runner resume`".into(),
            ));
        }
        let budget = &run.budget;
        if budget
            .max_iterations
            .is_some_and(|max| run.iterations >= max)
        {
            return Ok((
                RunStatus::Stopped,
                ExitReason::BudgetExhausted,
                format!("iteration budget of {} reached", run.iterations),
            ));
        }
        if budget
            .max_tasks
            .is_some_and(|max| run.tasks_completed >= max)
        {
            return Ok((
                RunStatus::Completed,
                ExitReason::BudgetExhausted,
                format!("completed the requested {} task(s)", run.tasks_completed),
            ));
        }
        if budget
            .max_minutes
            .is_some_and(|max| started.elapsed() >= Duration::from_secs(u64::from(max) * 60))
        {
            return Ok((
                RunStatus::Stopped,
                ExitReason::BudgetExhausted,
                "time budget reached".into(),
            ));
        }
        if run.consecutive_no_progress >= budget.max_consecutive_no_progress.max(1) {
            return Ok((
                RunStatus::Stopped,
                ExitReason::NoProgress,
                format!(
                    "stopped after {} consecutive iterations without completing a task",
                    run.consecutive_no_progress
                ),
            ));
        }

        if let Some(state) = engine.store.provider_state(&run.provider)?
            && state.status == "waiting"
            && state.resume_at.is_some_and(|at| at > Utc::now())
        {
            let failure = Failure {
                kind: FailureKind::UsageLimit,
                message: state
                    .reason
                    .unwrap_or_else(|| "provider is waiting for a usage reset".into()),
                retry_at: state.resume_at,
            };
            match handle_limit(
                engine,
                project,
                &run,
                &failure,
                options,
                cancel,
                &mut usage_waits,
            )? {
                Some(exit) => return Ok(exit),
                None => continue,
            }
        }

        let next = organizer::next_task(engine.store, project, &run.scope)?;
        let Some(task) = next.task else {
            if let Some(wake) = next.next_wake {
                (engine.notify)(&Notice::Info {
                    message: format!(
                        "waiting until {} for a retry cooldown",
                        wake.format("%H:%M:%S")
                    ),
                });
                match wait_until(engine.store, run_id, wake, cancel)? {
                    WaitResult::Elapsed => continue,
                    WaitResult::Stopped => {
                        return Ok((
                            RunStatus::Stopped,
                            ExitReason::StopRequested,
                            "run stopped on request".into(),
                        ));
                    }
                    WaitResult::Paused => {
                        return Ok((
                            RunStatus::Paused,
                            ExitReason::PauseRequested,
                            "run paused".into(),
                        ));
                    }
                }
            }
            if next.waiting_count > 0 || next.blocked_count > 0 || next.failed_count > 0 {
                return Ok((
                    RunStatus::Completed,
                    ExitReason::NoActionableTasks,
                    format!(
                        "no actionable tasks remain ({} waiting on others, {} blocked, {} failed)",
                        next.waiting_count, next.blocked_count, next.failed_count
                    ),
                ));
            }
            return Ok((
                RunStatus::Completed,
                ExitReason::ScopeComplete,
                "all tasks in scope are complete".into(),
            ));
        };

        let iteration = run_task(engine, project, &run, &task, options, cancel, supervisor)?;
        if let Some(supervisor) = supervisor {
            supervisor.clear_lease();
        }
        if let (Some(slot), Some(target)) =
            (run.scope.worktree_slot, run.scope.target_branch.as_deref())
        {
            let path = isolation::slot_path(engine.paths, project, slot);
            if path.exists()
                && let Err(error) = isolation::park(
                    &path,
                    &task,
                    target,
                    &format!(
                        "wip({}): progress from session {}",
                        task.key,
                        run.iterations + 1
                    ),
                )
            {
                event(
                    engine.store,
                    project,
                    run_id,
                    Some(&task),
                    None,
                    "git.commit_failed",
                    format!("could not save {}'s progress: {error}", task.key),
                    serde_json::Value::Null,
                );
            }
        }
        let run = engine.store.run(run_id)?;
        let (completed, progress) = match &iteration {
            Iteration::Completed => (1, true),
            Iteration::Continued => (0, true),
            Iteration::Attempted => (0, false),
            Iteration::Blocked { progressed, .. } => (0, *progressed),
            _ => (0, true),
        };
        let no_progress = if progress {
            0
        } else {
            run.consecutive_no_progress + 1
        };
        let iterations = if matches!(iteration, Iteration::Skipped) {
            run.iterations
        } else {
            run.iterations + 1
        };
        engine.store.record_run_progress(
            run_id,
            iterations,
            run.tasks_completed + completed,
            no_progress,
        )?;
        if matches!(iteration, Iteration::Completed | Iteration::Continued) {
            usage_waits = 0;
            if run.auto_resumes > 0 {
                engine.store.set_run_auto_resumes(run_id, 0)?;
            }
        }
        if let Iteration::Blocked { kind, reason, .. } = &iteration {
            if kind.is_shared() && last_shared_blocker == Some(*kind) {
                return Ok((
                    RunStatus::Stopped,
                    ExitReason::EnvironmentBlocked,
                    format!(
                        "stopped after two tasks in a row were blocked by the same {} problem ({reason}); fix it and start the run again",
                        kind.as_str().replace('_', " ")
                    ),
                ));
            }
            last_shared_blocker = kind.is_shared().then_some(*kind);
        } else if !matches!(iteration, Iteration::Skipped) {
            last_shared_blocker = None;
        }
        match iteration {
            Iteration::Completed
            | Iteration::Continued
            | Iteration::Attempted
            | Iteration::Blocked { .. }
            | Iteration::Skipped => {}
            Iteration::Stop => {
                return Ok((
                    RunStatus::Stopped,
                    ExitReason::StopRequested,
                    "run stopped on request".into(),
                ));
            }
            Iteration::Fatal(status, reason, message) => return Ok((status, reason, message)),
            Iteration::Transient(failure) => {
                let run = engine.store.run(run_id)?;
                if let Some(exit) = handle_limit(
                    engine,
                    project,
                    &run,
                    &failure,
                    options,
                    cancel,
                    &mut usage_waits,
                )? {
                    return Ok(exit);
                }
            }
        }
    }
}

fn handle_limit(
    engine: &mut Engine<'_>,
    project: &Project,
    run: &Run,
    failure: &Failure,
    options: &DriveOptions,
    cancel: &CancelFlag,
    usage_waits: &mut u32,
) -> EngineResult<Option<(RunStatus, ExitReason, String)>> {
    let now = Utc::now();
    let known_reset = failure.retry_at.filter(|at| *at > now);
    let resume_at = known_reset.unwrap_or_else(|| now + limit_backoff(*usage_waits));
    if known_reset.is_none() {
        *usage_waits += 1;
    }
    engine.store.set_provider_state(
        &run.provider,
        "waiting",
        Some(&failure.message),
        Some(resume_at),
        true,
    )?;
    if run.allow_provider_fallback {
        for candidate in &options.fallback_providers {
            if candidate == &run.provider {
                continue;
            }
            let available = engine.store.provider_state(candidate)?.is_none_or(|state| {
                state.status != "waiting" || state.resume_at.is_none_or(|at| at <= now)
            });
            if available && (engine.executors)(candidate).is_ok() {
                engine.store.set_run_provider(&run.id, candidate)?;
                event(
                    engine.store,
                    project,
                    &run.id,
                    None,
                    None,
                    "provider.fallback",
                    format!("switched from {} to {candidate}", run.provider),
                    serde_json::json!({ "from": run.provider, "to": candidate, "reason": failure.message }),
                );
                (engine.notify)(&Notice::ProviderSwitched {
                    from: run.provider.clone(),
                    to: candidate.clone(),
                });
                return Ok(None);
            }
        }
    }
    let reason = format!("{} ({})", failure.message, failure.kind.as_str());
    let exit_reason = if failure.kind == FailureKind::UsageLimit {
        ExitReason::UsageLimit
    } else {
        ExitReason::ProviderUnavailable
    };
    if known_reset.is_none() && *usage_waits > options.max_usage_limit_waits {
        return Ok(Some((
            RunStatus::Failed,
            exit_reason,
            format!(
                "gave up after {} provider waits without a stated reset time: {reason}",
                *usage_waits - 1
            ),
        )));
    }
    let wait = resume_at - now;
    if options.wait_for_limits && wait <= options.max_foreground_wait {
        engine
            .store
            .set_run_wait_info(&run.id, Some(resume_at), Some(&reason))?;
        event(
            engine.store,
            project,
            &run.id,
            None,
            None,
            "run.waiting",
            format!("waiting until {resume_at}: {reason}"),
            serde_json::json!({ "resume_at": resume_at, "known_reset": failure.retry_at.is_some() }),
        );
        (engine.notify)(&Notice::Waiting {
            until: resume_at,
            reason: reason.clone(),
            detached: false,
        });
        let result = wait_until(engine.store, &run.id, resume_at, cancel)?;
        engine.store.set_run_wait_info(&run.id, None, None)?;
        return Ok(match result {
            WaitResult::Elapsed => {
                engine
                    .store
                    .set_provider_state(&run.provider, "available", None, None, false)?;
                None
            }
            WaitResult::Stopped => Some((
                RunStatus::Stopped,
                ExitReason::StopRequested,
                "run stopped on request".into(),
            )),
            WaitResult::Paused => Some((
                RunStatus::Paused,
                ExitReason::PauseRequested,
                "run paused".into(),
            )),
        });
    }
    engine
        .store
        .set_run_waiting(&run.id, Some(resume_at), &reason)?;
    event(
        engine.store,
        project,
        &run.id,
        None,
        None,
        "run.waiting",
        format!("waiting until {resume_at}: {reason}"),
        serde_json::json!({ "resume_at": resume_at, "detached": true }),
    );
    (engine.notify)(&Notice::Waiting {
        until: resume_at,
        reason: reason.clone(),
        detached: true,
    });
    Ok(Some((
        RunStatus::Waiting,
        exit_reason,
        format!(
            "waiting until {} ({reason}); the daemon resumes it automatically",
            resume_at.format("%Y-%m-%d %H:%M UTC")
        ),
    )))
}

struct Workspace {
    git: Option<Git>,
    baseline_head: Option<String>,
    baseline_dirty: Vec<String>,
    session_start_tree: Option<String>,
    task_start_tree: Option<String>,
}

impl Workspace {
    fn snapshot(root: &Path) -> Workspace {
        let git = Git::try_open(root);
        let baseline_head = git.as_ref().and_then(Git::head);
        let baseline_dirty = git
            .as_ref()
            .and_then(|git| git.status().ok())
            .map(|status| {
                status
                    .changes
                    .into_iter()
                    .map(|change| change.path)
                    .collect()
            })
            .unwrap_or_default();
        let tree = git.as_ref().and_then(|git| git.working_tree_id().ok());
        Workspace {
            session_start_tree: tree.clone(),
            task_start_tree: tree,
            git,
            baseline_head,
            baseline_dirty,
        }
    }

    fn for_task(
        store: &Store,
        project: &Project,
        root: &Path,
        task: &Task,
    ) -> EngineResult<Workspace> {
        let previous = store
            .checkpoints(project.id, Some(task.id), 1)?
            .into_iter()
            .next();
        let carried = previous.filter(|checkpoint| {
            checkpoint
                .data
                .get("carry_baseline")
                .and_then(|v| v.as_bool())
                == Some(true)
        });
        let Some(checkpoint) = carried else {
            return Ok(Workspace::snapshot(root));
        };
        let baseline_head = checkpoint
            .data
            .get("baseline_head")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let baseline_dirty = checkpoint
            .data
            .get("baseline_dirty")
            .and_then(|v| v.as_array())
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let git = Git::try_open(root);
        let tree = git.as_ref().and_then(|git| git.working_tree_id().ok());
        let task_start_tree = checkpoint
            .data
            .get("baseline_tree")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .or_else(|| tree.clone());
        Ok(Workspace {
            session_start_tree: tree,
            task_start_tree,
            git,
            baseline_head,
            baseline_dirty,
        })
    }

    fn untouched(&self) -> bool {
        match (&self.git, &self.task_start_tree) {
            (Some(git), Some(start)) => git.working_tree_id().is_ok_and(|now| &now == start),
            _ => false,
        }
    }

    fn current_tree(&self) -> Option<String> {
        self.git.as_ref().and_then(|git| git.working_tree_id().ok())
    }

    fn progressed(&self, changed: &[String], end_tree: Option<&str>) -> bool {
        match (end_tree, self.session_start_tree.as_deref()) {
            (Some(after), Some(before)) => after != before,
            _ => !changed.is_empty(),
        }
    }

    fn changed_files(&self, reported: &[String]) -> Vec<String> {
        match &self.git {
            Some(git) => git
                .changed_files_since(self.baseline_head.as_deref())
                .unwrap_or_default()
                .into_iter()
                .filter(|file| {
                    !self.baseline_dirty.contains(file) && !file.starts_with(".agent-runner/")
                })
                .collect(),
            None => reported.to_vec(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn record_failed_attempt(
    engine: &mut Engine<'_>,
    project: &Project,
    run_id: &str,
    task: &Task,
    session_id: &str,
    reason: &str,
    details: &str,
    workspace: &Workspace,
    retry_base: chrono::Duration,
) -> EngineResult<Iteration> {
    let attempts_before = engine.store.task(task.id)?.attempts;
    let cooldown = retry_cooldown(retry_base, attempts_before + 1);
    let updated = engine
        .store
        .record_failed_attempt(task.id, Some(Utc::now() + cooldown))?;
    let exhausted = updated.attempts_exhausted();
    let target = if exhausted {
        TaskStatus::Failed
    } else {
        TaskStatus::Retrying
    };
    let note = if exhausted {
        format!("failed after {} attempts: {reason}", updated.attempts)
    } else {
        reason.to_string()
    };
    engine.store.transition_task(
        task.id,
        target,
        Some(&note),
        "agent-runner",
        Some(run_id),
        None,
    )?;
    let body = if details.trim().is_empty() {
        reason.to_string()
    } else {
        format!("{reason}\n\n{}", excerpt(details, 1_500))
    };
    engine.store.add_memory(&NewMemory {
        project_id: project.id,
        kind: MemoryKind::Failure,
        title: format!("{} attempt {} failed", task.key, updated.attempts),
        body,
        tags: vec!["attempt".into()],
        provenance: Provenance {
            origin: "run".into(),
            reference: Some(task.key.clone()),
            session_id: Some(session_id.to_string()),
            run_id: Some(run_id.to_string()),
        },
        task_id: Some(task.id),
    })?;
    checkpoint(
        engine.store,
        project,
        run_id,
        task,
        session_id,
        &format!("{} {}: {note}", task.key, target),
        workspace,
        true,
        serde_json::Value::Null,
    )?;
    event(
        engine.store,
        project,
        run_id,
        Some(task),
        Some(session_id),
        "task.attempt_failed",
        note.clone(),
        serde_json::json!({ "attempt": updated.attempts, "exhausted": exhausted }),
    );
    (engine.notify)(&Notice::TaskRetry {
        key: task.key.clone(),
        reason: note,
        exhausted,
    });
    Ok(Iteration::Attempted)
}

struct Continuation<'a> {
    reason: &'a str,
    summary: Option<&'a str>,
    details: &'a str,
    changed: &'a [String],
}

#[allow(clippy::too_many_arguments)]
fn continue_task(
    engine: &mut Engine<'_>,
    project: &Project,
    run_id: &str,
    task: &Task,
    session_id: &str,
    workspace: &Workspace,
    limit: u32,
    continuation: &Continuation<'_>,
) -> EngineResult<Iteration> {
    let updated = engine.store.record_continuation(task.id)?;
    let note = format!(
        "continuing in a new session ({}/{limit}): {}",
        updated.continuations, continuation.reason
    );
    engine.store.transition_task(
        task.id,
        TaskStatus::Pending,
        Some(&note),
        "agent-runner",
        Some(run_id),
        None,
    )?;
    checkpoint(
        engine.store,
        project,
        run_id,
        task,
        session_id,
        &format!("{} in progress: {}", task.key, continuation.reason),
        workspace,
        true,
        serde_json::json!({
            "continuation": true,
            "reason": continuation.reason,
            "agent_summary": continuation.summary,
            "details": excerpt(continuation.details, 2_000),
            "changed_files": continuation.changed.iter().take(60).collect::<Vec<_>>(),
        }),
    )?;
    event(
        engine.store,
        project,
        run_id,
        Some(task),
        Some(session_id),
        "task.continued",
        note,
        serde_json::json!({ "continuation": updated.continuations, "limit": limit, "reason": continuation.reason }),
    );
    (engine.notify)(&Notice::TaskContinued {
        key: task.key.clone(),
        reason: continuation.reason.to_string(),
        session: updated.continuations + 1,
        limit: limit + 1,
    });
    Ok(Iteration::Continued)
}

fn continuation_brief(
    store: &Store,
    project: &Project,
    task: &Task,
) -> EngineResult<Option<String>> {
    let Some(previous) = store
        .checkpoints(project.id, Some(task.id), 1)?
        .into_iter()
        .next()
    else {
        return Ok(None);
    };
    if previous.data.get("continuation").and_then(|v| v.as_bool()) != Some(true) {
        return Ok(None);
    }
    let text = |key: &str| {
        previous
            .data
            .get(key)
            .and_then(|v| v.as_str())
            .filter(|v| !v.trim().is_empty())
            .map(str::to_string)
    };
    let mut brief = format!(
        "This task was started in an earlier session that ended before it was finished ({}). The repository already contains that work: inspect it and continue from where it stopped instead of starting over.\n",
        text("reason").unwrap_or_else(|| "session ended early".into())
    );
    if let Some(summary) = text("agent_summary") {
        brief.push_str(&format!("\nPrevious session summary: {summary}\n"));
    }
    let files: Vec<String> = previous
        .data
        .get("changed_files")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if !files.is_empty() {
        brief.push_str(&format!("\nFiles changed so far: {}\n", files.join(", ")));
    }
    if let Some(details) = text("details") {
        brief.push_str(&format!("\nOutstanding problems:\n```\n{details}\n```\n"));
    }
    Ok(Some(brief))
}

#[allow(clippy::too_many_arguments)]
fn checkpoint(
    store: &mut Store,
    project: &Project,
    run_id: &str,
    task: &Task,
    session_id: &str,
    summary: &str,
    workspace: &Workspace,
    carry_baseline: bool,
    extra: serde_json::Value,
) -> EngineResult<()> {
    let status = workspace.git.as_ref().and_then(|git| git.status().ok());
    let mut data = serde_json::json!({
        "task": task.key,
        "baseline_head": workspace.baseline_head,
        "baseline_dirty": workspace.baseline_dirty,
        "carry_baseline": carry_baseline,
        "baseline_tree": workspace.task_start_tree,
    });
    if let (Some(target), serde_json::Value::Object(extra)) = (data.as_object_mut(), extra) {
        target.extend(extra);
    }
    store.add_checkpoint(&Checkpoint {
        id: 0,
        project_id: project.id,
        run_id: Some(run_id.to_string()),
        task_id: Some(task.id),
        session_id: Some(session_id.to_string()),
        summary: summary.to_string(),
        git_head: workspace.git.as_ref().and_then(Git::head),
        git_dirty: status.as_ref().is_some_and(|s| s.is_dirty()),
        data,
        created_at: Utc::now(),
    })?;
    Ok(())
}

fn release(store: &mut Store, task: &Task, run_id: &str, reason: &str) -> EngineResult<()> {
    let current = store.task(task.id)?;
    if current.status.is_active() {
        store.transition_task(
            task.id,
            TaskStatus::Pending,
            Some(reason),
            "agent-runner",
            Some(run_id),
            None,
        )?;
    }
    Ok(())
}

fn session_status(outcome: &ExecutionOutcome) -> SessionStatus {
    match outcome.failure.as_ref().map(|f| f.kind) {
        None => SessionStatus::Succeeded,
        Some(FailureKind::Cancelled) => SessionStatus::Cancelled,
        Some(FailureKind::Timeout) => SessionStatus::TimedOut,
        Some(_) => SessionStatus::Failed,
    }
}

fn session_paths(paths: &AppPaths, run_id: &str, task: &Task, attempt: u32) -> (PathBuf, PathBuf) {
    let directory = paths.sessions_dir().join(short(run_id));
    let base = if task.continuations == 0 {
        format!("{}-attempt-{attempt}", task.key)
    } else {
        format!(
            "{}-attempt-{attempt}-session-{}",
            task.key,
            task.continuations + 1
        )
    };
    let mut stem = base.clone();
    let mut suffix = 2;
    while directory.join(format!("{stem}.log")).exists()
        || directory.join(format!("{stem}.prompt.md")).exists()
    {
        stem = format!("{base}-{suffix}");
        suffix += 1;
    }
    (
        directory.join(format!("{stem}.log")),
        directory.join(format!("{stem}.prompt.md")),
    )
}

/// Longest command output kept per event; the end of the output is kept, where failures show.
const OUTPUT_EXCERPT_CHARS: usize = 4_000;

/// Turns a provider event into a stored session event. Everything the agent printed goes through
/// secret redaction first, since events are shown in the dashboard and exported in reports.
fn session_event(event: &ProviderEvent) -> Option<(&'static str, String, serde_json::Value)> {
    let clean = |text: &str, limit: usize| excerpt(&redact_secrets(text), limit);
    Some(match event {
        ProviderEvent::SessionStarted {
            native_session_id,
            model,
        } => (
            "agent.session",
            format!("provider session {native_session_id}"),
            serde_json::json!({ "native_session_id": native_session_id, "model": model }),
        ),
        ProviderEvent::Message { text } => {
            ("agent.message", clean(text, 2_000), serde_json::Value::Null)
        }
        ProviderEvent::ToolUse { tool, detail } => (
            "agent.tool",
            if detail.is_empty() {
                tool.clone()
            } else {
                format!("{tool}: {}", clean(detail, 300))
            },
            serde_json::json!({ "tool": tool }),
        ),
        ProviderEvent::CommandExecuted {
            command,
            exit_code,
            output,
        } => (
            "agent.command",
            clean(command, 1_000),
            serde_json::json!({
                "exit_code": exit_code,
                "output": output.as_deref().map(|text| clean(text, OUTPUT_EXCERPT_CHARS)),
            }),
        ),
        ProviderEvent::CommandOutput {
            command,
            output,
            failed,
        } => (
            "agent.command_output",
            clean(command, 1_000),
            serde_json::json!({ "output": clean(output, OUTPUT_EXCERPT_CHARS), "failed": failed }),
        ),
        ProviderEvent::FileChanged { path } => {
            ("agent.file_changed", path.clone(), serde_json::Value::Null)
        }
        ProviderEvent::RateLimit {
            status, limit_type, ..
        } if status != "allowed" => (
            "agent.rate_limit",
            format!("{} limit {status}", limit_type.clone().unwrap_or_default()),
            serde_json::to_value(event).unwrap_or_default(),
        ),
        ProviderEvent::Error { message } => (
            "agent.error",
            clean(message, 1_000),
            serde_json::Value::Null,
        ),
        _ => return None,
    })
}

fn run_task(
    engine: &mut Engine<'_>,
    project: &Project,
    run: &Run,
    task: &Task,
    options: &DriveOptions,
    cancel: &CancelFlag,
    supervisor: Option<&Supervisor>,
) -> EngineResult<Iteration> {
    let run_id = run.id.as_str();
    let project_root = Path::new(&project.root_path);
    if !project_root.is_dir() {
        return Ok(Iteration::Fatal(
            RunStatus::Failed,
            ExitReason::Error,
            format!("project directory {} is missing", project.root_path),
        ));
    }
    let executor = match (engine.executors)(&run.provider) {
        Ok(executor) => executor,
        Err(message) => {
            return Ok(Iteration::Fatal(
                RunStatus::Failed,
                ExitReason::ProviderUnavailable,
                message,
            ));
        }
    };
    let config = ProjectConfig::load_for(engine.paths, &project.slug, project_root)?.config;
    let gates: Vec<VerificationCommand> =
        match verification::trusted_commands(engine.store, engine.paths, project) {
            Ok(gates) => gates,
            Err(EngineError::PermissionRequired(message)) => {
                return Ok(Iteration::Fatal(
                    RunStatus::Failed,
                    ExitReason::PermissionRequired,
                    message,
                ));
            }
            Err(error) => return Err(error),
        };
    if run.mode == ExecutionMode::Managed && !gates.iter().any(|gate| gate.required) {
        return Ok(Iteration::Fatal(
            RunStatus::Failed,
            ExitReason::PermissionRequired,
            MANAGED_NEEDS_GATES.into(),
        ));
    }
    let ttl = chrono::Duration::minutes(i64::from(run.budget.session_timeout_minutes) + 10);
    if !engine
        .store
        .acquire_lease(task.id, run_id, Utc::now() + ttl, Some(run_id))?
    {
        return Ok(Iteration::Skipped);
    }
    if let Some(supervisor) = supervisor {
        supervisor.track_lease(task.id, ttl);
    }
    let slot_root = match (run.scope.worktree_slot, run.scope.target_branch.as_deref()) {
        (Some(slot), Some(target)) => {
            match isolation::prepare_slot(engine.paths, project, slot, task, target) {
                Ok(prepared) => {
                    if let Some(reference) = &prepared.rescued {
                        event(
                            engine.store,
                            project,
                            &run.id,
                            Some(task),
                            None,
                            "git.rescued",
                            format!(
                                "saved changes left in the isolated worktree to {reference} before starting {}",
                                task.key
                            ),
                            serde_json::json!({ "ref": reference }),
                        );
                    }
                    Some(prepared.path)
                }
                Err(error) => {
                    release(engine.store, task, run_id, &error.to_string())?;
                    return Ok(Iteration::Fatal(
                        RunStatus::Failed,
                        ExitReason::Error,
                        format!("could not prepare the isolated worktree: {error}"),
                    ));
                }
            }
        }
        _ => None,
    };
    let root = slot_root.as_deref().unwrap_or(project_root);
    let workspace = Workspace::for_task(engine.store, project, root, task)?;
    let task = engine.store.task(task.id)?;
    let attempt = task.attempts + 1;
    let level = match run.mode {
        ExecutionMode::Native => ContextLevel::Minimal,
        _ => config.execution.context.unwrap_or(options.context),
    };
    let packet = context::build_packet(
        engine.store,
        project,
        &task,
        options.context_budget_tokens,
        level,
        Some(ProviderInstructions {
            provider: executor.id(),
            settings: &options.instruction_settings,
        }),
    )?;
    let continuation = continuation_brief(engine.store, project, &task)?;
    let prompt = build_task_prompt(&PromptInputs {
        mode: run.mode,
        continuation: continuation.as_deref(),
        project,
        task: &task,
        packet: &packet,
        gates: &gates,
        workflow_instructions: options.workflow_instructions.as_deref(),
        allow_commits: false,
        attempt,
    });
    let (log_path, prompt_path) = session_paths(engine.paths, run_id, &task, attempt);
    if let Some(parent) = prompt_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let redacted = agent_runner_core::text::redact_secrets(&prompt);
    std::fs::write(&prompt_path, &redacted)?;
    let agent_input = (redacted != prompt).then(|| prompt_path.with_extension("input.md"));
    if let Some(input) = &agent_input {
        std::fs::write(input, &prompt)?;
    }
    let session = engine.store.create_session(&NewSession {
        project_id: project.id,
        run_id: Some(run_id.to_string()),
        task_id: Some(task.id),
        provider: executor.id().to_string(),
        model: None,
        origin: SessionOrigin::AgentRunner,
        objective: Some(format!("{} {}", task.key, task.title)),
        attempt,
        log_path: Some(log_path.to_string_lossy().to_string()),
        native_session_id: None,
        start_tree: workspace.session_start_tree.clone(),
    })?;
    event(
        engine.store,
        project,
        run_id,
        Some(&task),
        Some(&session.id),
        "task.started",
        format!(
            "{} attempt {attempt} with {}",
            task.key,
            executor.display_name()
        ),
        serde_json::json!({ "context_tokens": packet.total_tokens, "context_sections": packet.sections.iter().map(|s| &s.title).collect::<Vec<_>>(), "omitted": packet.omitted }),
    );
    (engine.notify)(&Notice::TaskStarted {
        key: task.key.clone(),
        title: task.title.clone(),
        attempt,
        provider: executor.id().to_string(),
    });

    let request = ExecutionRequest {
        cwd: root.to_path_buf(),
        prompt,
        model: None,
        resume_session: None,
        timeout: Duration::from_secs(u64::from(run.budget.session_timeout_minutes.max(1)) * 60),
        prompt_file: Some(agent_input.clone().unwrap_or_else(|| prompt_path.clone())),
        allowed_commands: gates.iter().map(|gate| gate.run.clone()).collect(),
        read_only: false,
    };
    let outcome = {
        let store = &mut *engine.store;
        let notify = &mut *engine.notify;
        let session_id = session.id.clone();
        let mut on_event = |provider_event: &ProviderEvent| {
            let Some((kind, message, payload)) = session_event(provider_event) else {
                return;
            };
            if let ProviderEvent::Message { text } = provider_event {
                let first = text
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or_default();
                notify(&Notice::Agent {
                    summary: first.chars().take(160).collect(),
                });
            }
            let _ = store.add_event(&NewEvent {
                project_id: Some(project.id),
                run_id: Some(run_id.to_string()),
                session_id: Some(session_id.clone()),
                task_id: Some(task.id),
                kind: kind.to_string(),
                message,
                payload,
            });
        };
        executor.execute(&request, Some(&log_path), cancel, &mut on_event, &mut || {})
    };
    if let Some(input) = &agent_input {
        let _ = std::fs::remove_file(input);
    }

    let changed = workspace.changed_files(&outcome.files_touched);
    let mut report = parse_report(outcome.final_message.as_deref());
    let gates = if !gates.is_empty()
        && !changed.is_empty()
        && changed.iter().all(|file| is_documentation(file))
    {
        event(
            engine.store,
            project,
            run_id,
            Some(&task),
            Some(&session.id),
            "verification.skipped",
            format!(
                "{} changed only documentation; build and test commands were not run",
                task.key
            ),
            serde_json::json!({ "files": changed }),
        );
        Vec::new()
    } else {
        gates
    };
    let end_tree = workspace.current_tree();
    let progressed = workspace.progressed(&changed, end_tree.as_deref());
    let continuation_limit = config.execution.max_continuations;
    let can_continue = progressed && task.continuations < continuation_limit;
    engine.store.finish_session(
        &session.id,
        &SessionOutcome {
            status: Some(session_status(&outcome)),
            exit_reason: outcome
                .failure
                .as_ref()
                .map(|f| format!("{}: {}", f.kind.as_str(), f.message)),
            native_session_id: outcome.native_session_id.clone(),
            model: outcome.model.clone(),
            usage: outcome.usage.clone(),
            files_changed: changed.clone(),
            summary: report.summary.clone(),
            end_tree,
        },
    )?;

    if let Some(failure) = outcome.failure.clone() {
        return match failure.kind {
            FailureKind::Cancelled => {
                release(engine.store, &task, run_id, "run stopped during execution")?;
                Ok(Iteration::Stop)
            }
            kind if kind.is_transient() => {
                release(
                    engine.store,
                    &task,
                    run_id,
                    &format!("provider unavailable: {}", failure.message),
                )?;
                checkpoint(
                    engine.store,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &format!("{} paused: {}", task.key, failure.message),
                    &workspace,
                    true,
                    serde_json::Value::Null,
                )?;
                Ok(Iteration::Transient(failure))
            }
            FailureKind::Authentication | FailureKind::NotInstalled | FailureKind::Unsupported => {
                release(engine.store, &task, run_id, &failure.message)?;
                let reason = if failure.kind == FailureKind::Authentication {
                    ExitReason::AuthenticationRequired
                } else {
                    ExitReason::ProviderUnavailable
                };
                Ok(Iteration::Fatal(
                    RunStatus::Failed,
                    reason,
                    format!("{}: {}", executor.display_name(), failure.message),
                ))
            }
            _ if can_continue => {
                let reason = if failure.kind.ends_session_early() {
                    format!("the session ended early ({})", failure.kind.as_str())
                } else {
                    format!(
                        "the session ended with an error after making changes ({}: {})",
                        failure.kind.as_str(),
                        failure.message
                    )
                };
                continue_task(
                    engine,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &workspace,
                    continuation_limit,
                    &Continuation {
                        reason: &reason,
                        summary: report.summary.as_deref(),
                        details: "",
                        changed: &changed,
                    },
                )
            }
            _ => {
                let details = std::fs::read_to_string(&log_path)
                    .map(|log| excerpt(&log, 1_500))
                    .unwrap_or_default();
                record_failed_attempt(
                    engine,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &format!("{}: {}", failure.kind.as_str(), failure.message),
                    &details,
                    &workspace,
                    options.retry_base,
                )
            }
        };
    }

    if report.status == ReportedStatus::Blocked {
        let reason = report
            .blocker
            .clone()
            .or(report.summary.clone())
            .unwrap_or_default();
        let kind = BlockerKind::classify(&reason);
        if kind.is_agent_environment() && progressed && !gates.is_empty() {
            event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "task.blocker_checked",
                format!(
                    "{} was reported blocked by the agent's environment ({reason}); running verification outside the agent instead",
                    task.key
                ),
                serde_json::json!({ "reason": reason, "kind": kind }),
            );
            report.status = ReportedStatus::Completed;
        }
    }

    match report.status {
        ReportedStatus::Blocked => {
            let reason = report
                .blocker
                .clone()
                .or(report.summary.clone())
                .unwrap_or_else(|| "agent reported a blocker".into());
            let kind = BlockerKind::classify(&reason);
            engine.store.transition_task(
                task.id,
                TaskStatus::Blocked,
                Some(&reason),
                "agent",
                Some(run_id),
                None,
            )?;
            engine.store.set_blocker_kind(task.id, Some(kind))?;
            engine.store.add_memory(&NewMemory {
                project_id: project.id,
                kind: MemoryKind::Episodic,
                title: format!("{} blocked", task.key),
                body: reason.clone(),
                tags: vec!["blocker".into()],
                provenance: Provenance {
                    origin: "agent_report".into(),
                    reference: Some(task.key.clone()),
                    session_id: Some(session.id.clone()),
                    run_id: Some(run_id.to_string()),
                },
                task_id: Some(task.id),
            })?;
            checkpoint(
                engine.store,
                project,
                run_id,
                &task,
                &session.id,
                &format!("{} blocked: {reason}", task.key),
                &workspace,
                false,
                serde_json::Value::Null,
            )?;
            event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "task.blocked",
                format!("{} blocked: {reason}", task.key),
                serde_json::json!({ "reason": reason, "kind": kind, "preserved_changes": progressed }),
            );
            (engine.notify)(&Notice::TaskBlocked {
                key: task.key.clone(),
                reason: reason.clone(),
            });
            return Ok(Iteration::Blocked {
                progressed,
                kind,
                reason,
            });
        }
        ReportedStatus::Failed => {
            let reason = report
                .summary
                .clone()
                .unwrap_or_else(|| "agent reported that it could not finish".into());
            return record_failed_attempt(
                engine,
                project,
                run_id,
                &task,
                &session.id,
                &format!("agent reported failure: {reason}"),
                "",
                &workspace,
                options.retry_base,
            );
        }
        ReportedStatus::Partial => {
            if can_continue {
                return continue_task(
                    engine,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &workspace,
                    continuation_limit,
                    &Continuation {
                        reason: "the agent reported partial progress",
                        summary: report.summary.as_deref(),
                        details: "",
                        changed: &changed,
                    },
                );
            }
            let reason = if progressed {
                format!(
                    "the agent reported partial progress and the limit of {continuation_limit} continuation(s) was reached"
                )
            } else {
                "the agent reported partial progress but the repository did not change".to_string()
            };
            return record_failed_attempt(
                engine,
                project,
                run_id,
                &task,
                &session.id,
                &reason,
                report.summary.as_deref().unwrap_or_default(),
                &workspace,
                options.retry_base,
            );
        }
        ReportedStatus::Completed | ReportedStatus::Unknown => {}
    }

    if run.mode == ExecutionMode::Managed && report.status == ReportedStatus::Unknown {
        if can_continue {
            return continue_task(
                engine,
                project,
                run_id,
                &task,
                &session.id,
                &workspace,
                continuation_limit,
                &Continuation {
                    reason: "the session ended without reporting completion",
                    summary: report.summary.as_deref(),
                    details: "",
                    changed: &changed,
                },
            );
        }
        return record_failed_attempt(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            "the agent did not report completion, which managed runs require",
            "",
            &workspace,
            options.retry_base,
        );
    }
    if report.status == ReportedStatus::Unknown && gates.is_empty() && can_continue {
        return continue_task(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            &workspace,
            continuation_limit,
            &Continuation {
                reason: "the session ended without reporting completion",
                summary: report.summary.as_deref(),
                details: "",
                changed: &changed,
            },
        );
    }
    if report.status == ReportedStatus::Unknown && gates.is_empty() {
        return record_failed_attempt(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            if changed.is_empty() {
                "the agent did not report completion and no repository changes were observed"
            } else {
                "the agent did not report completion and no further progress was observed"
            },
            "",
            &workspace,
            options.retry_base,
        );
    }
    let untouched = workspace.untouched();
    if report.status == ReportedStatus::Unknown && untouched {
        return record_failed_attempt(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            "the session changed nothing and did not report completion",
            "",
            &workspace,
            options.retry_base,
        );
    }
    if config.execution.require_changes && changed.is_empty() {
        return record_failed_attempt(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            "no repository changes were observed",
            "",
            &workspace,
            options.retry_base,
        );
    }

    engine.store.transition_task(
        task.id,
        TaskStatus::Verifying,
        Some("running verification gates"),
        "agent-runner",
        Some(run_id),
        None,
    )?;
    let notify = &mut *engine.notify;
    let verification = verification::run_gates(
        engine.store,
        project,
        &gates,
        &VerificationContext {
            task_id: Some(task.id),
            run_id: Some(run_id),
            session_id: Some(&session.id),
            workdir: slot_root.as_deref(),
        },
        cancel,
        |gate| {
            notify(&Notice::Gate {
                name: gate.name.clone(),
                passed: gate.passed,
                duration_ms: gate.duration_ms,
            })
        },
    )?;
    if cancel.is_cancelled() {
        release(
            engine.store,
            &task,
            run_id,
            "run stopped during verification",
        )?;
        return Ok(Iteration::Stop);
    }
    if !verification.passed {
        let details = verification
            .failures()
            .iter()
            .map(|gate| format!("$ {}\n{}", gate.command, gate.output_excerpt))
            .collect::<Vec<_>>()
            .join("\n\n");
        if can_continue {
            let reason = format!(
                "verification has not passed yet: {}",
                verification.summary()
            );
            return continue_task(
                engine,
                project,
                run_id,
                &task,
                &session.id,
                &workspace,
                continuation_limit,
                &Continuation {
                    reason: &reason,
                    summary: report.summary.as_deref(),
                    details: &details,
                    changed: &changed,
                },
            );
        }
        return record_failed_attempt(
            engine,
            project,
            run_id,
            &task,
            &session.id,
            &format!("verification failed: {}", verification.summary()),
            &details,
            &workspace,
            options.retry_base,
        );
    }

    // Managed runs review every change, with the run's own provider when no reviewer is set.
    let reviewer = config
        .review
        .as_ref()
        .map(|r| r.provider.as_str())
        .or((run.mode == ExecutionMode::Managed).then_some(run.provider.as_str()));
    if let Some(reviewer) = reviewer
        && !untouched
    {
        match request_review(
            engine,
            project,
            run_id,
            &task,
            reviewer,
            &workspace,
            &verification.summary(),
            cancel,
        )? {
            ReviewOutcome::Approved(summary) => event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "review.approved",
                format!("{} approved by {reviewer}: {summary}", task.key),
                serde_json::Value::Null,
            ),
            ReviewOutcome::ChangesRequested(findings) => {
                let details = findings.join("\n");
                if task.continuations < continuation_limit {
                    return continue_task(
                        engine,
                        project,
                        run_id,
                        &task,
                        &session.id,
                        &workspace,
                        continuation_limit,
                        &Continuation {
                            reason: &format!("the reviewer ({reviewer}) requested changes"),
                            summary: report.summary.as_deref(),
                            details: &details,
                            changed: &changed,
                        },
                    );
                }
                return record_failed_attempt(
                    engine,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &format!("the reviewer ({reviewer}) requested changes"),
                    &details,
                    &workspace,
                    options.retry_base,
                );
            }
            ReviewOutcome::Unavailable(reason) if run.mode == ExecutionMode::Managed => {
                return record_failed_attempt(
                    engine,
                    project,
                    run_id,
                    &task,
                    &session.id,
                    &format!("the review could not run, which managed runs require: {reason}"),
                    "",
                    &workspace,
                    options.retry_base,
                );
            }
            ReviewOutcome::Unavailable(reason) => event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "review.unavailable",
                format!("{} was completed without review: {reason}", task.key),
                serde_json::Value::Null,
            ),
        }
    }
    let source = if !gates.iter().any(|gate| gate.required) || untouched {
        CompletionSource::AgentReported
    } else {
        CompletionSource::Verified
    };
    if let Some(slot) = &slot_root {
        let message = format!(
            "{}: {}\n\nTask: {}",
            commit_prefix(task.kind),
            task.title.to_lowercase(),
            task.key
        );
        let target = run
            .scope
            .target_branch
            .clone()
            .unwrap_or_else(|| isolation::LEGACY_INTEGRATION_BRANCH.to_string());
        match isolation::integrate(engine.paths, project, slot, &task, &target, &message)? {
            Integration::Merged(sha) => event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "git.commit",
                format!(
                    "committed {} to {} at {}",
                    task.key,
                    target,
                    &sha[..sha.len().min(10)]
                ),
                serde_json::json!({ "sha": sha, "branch": target }),
            ),
            Integration::Conflict(files) => {
                let reason = format!(
                    "verified, but applying it to {} conflicts in {}; the work is saved at {}",
                    target,
                    files.join(", "),
                    isolation::task_ref(&task)
                );
                engine.store.transition_task(
                    task.id,
                    TaskStatus::Blocked,
                    Some(&reason),
                    "agent-runner",
                    Some(run_id),
                    None,
                )?;
                engine
                    .store
                    .set_blocker_kind(task.id, Some(BlockerKind::Conflict))?;
                event(
                    engine.store,
                    project,
                    run_id,
                    Some(&task),
                    Some(&session.id),
                    "task.blocked",
                    format!("{} blocked: {reason}", task.key),
                    serde_json::json!({ "conflicts": files, "kind": BlockerKind::Conflict }),
                );
                (engine.notify)(&Notice::TaskBlocked {
                    key: task.key.clone(),
                    reason: reason.clone(),
                });
                return Ok(Iteration::Blocked {
                    progressed: true,
                    kind: BlockerKind::Conflict,
                    reason,
                });
            }
        }
    }
    let summary = report
        .summary
        .clone()
        .unwrap_or_else(|| format!("{} completed", task.title));
    engine.store.transition_task(
        task.id,
        TaskStatus::Completed,
        Some(&summary),
        "agent-runner",
        Some(run_id),
        Some(source),
    )?;
    let mut body = summary.clone();
    if !changed.is_empty() {
        body.push_str(&format!(
            "\nFiles: {}",
            changed
                .iter()
                .take(20)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    body.push_str(&format!("\nVerification: {}", verification.summary()));
    engine.store.add_memory(&NewMemory {
        project_id: project.id,
        kind: MemoryKind::Episodic,
        title: format!("{} completed: {}", task.key, task.title),
        body,
        tags: vec!["completed".into()],
        provenance: Provenance {
            origin: "run".into(),
            reference: Some(task.key.clone()),
            session_id: Some(session.id.clone()),
            run_id: Some(run_id.to_string()),
        },
        task_id: Some(task.id),
    })?;
    for title in &report.follow_up {
        let hash = normalized_hash(title);
        if engine
            .store
            .requirement_by_hash(project.id, &hash)?
            .is_none()
        {
            engine.store.create_requirement(
                project.id,
                &NewRequirement {
                    title: title.clone(),
                    body: Some(format!(
                        "Proposed by the agent while completing {}",
                        task.key
                    )),
                    feature_id: task.feature_id,
                    source_ref: Some(format!("session:{}", session.id)),
                    content_hash: hash,
                },
            )?;
        }
    }
    if slot_root.is_none()
        && config.execution.commit_after_task
        && let Some(git) = &workspace.git
        && !changed.is_empty()
    {
        let message = format!(
            "{}: {}\n\nTask: {}",
            commit_prefix(task.kind),
            task.title.to_lowercase(),
            task.key
        );
        match git.commit_paths(&message, &changed) {
            Ok(Some(sha)) => event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "git.commit",
                format!("committed {}", &sha[..sha.len().min(10)]),
                serde_json::json!({ "sha": sha, "files": changed }),
            ),
            Ok(None) => {}
            Err(error) => event(
                engine.store,
                project,
                run_id,
                Some(&task),
                Some(&session.id),
                "git.commit_failed",
                error.to_string(),
                serde_json::Value::Null,
            ),
        }
    }
    checkpoint(
        engine.store,
        project,
        run_id,
        &task,
        &session.id,
        &format!("{} completed ({}): {summary}", task.key, source),
        &workspace,
        false,
        serde_json::Value::Null,
    )?;
    event(
        engine.store,
        project,
        run_id,
        Some(&task),
        Some(&session.id),
        "task.completed",
        summary.clone(),
        serde_json::json!({ "source": source, "files": changed, "verification": verification.summary() }),
    );
    (engine.notify)(&Notice::TaskCompleted {
        key: task.key.clone(),
        source,
        summary: report.summary,
    });
    Ok(Iteration::Completed)
}

enum ReviewOutcome {
    Approved(String),
    ChangesRequested(Vec<String>),
    Unavailable(String),
}

#[allow(clippy::too_many_arguments)]
fn request_review(
    engine: &mut Engine<'_>,
    project: &Project,
    run_id: &str,
    task: &Task,
    provider: &str,
    workspace: &Workspace,
    verification: &str,
    cancel: &CancelFlag,
) -> EngineResult<ReviewOutcome> {
    let Some(git) = &workspace.git else {
        return Ok(ReviewOutcome::Unavailable(
            "reviews need a git repository to show the changes".into(),
        ));
    };
    let diff = match git.diff_from(workspace.baseline_head.as_deref()) {
        Ok(diff) => diff,
        Err(error) => return Ok(ReviewOutcome::Unavailable(error.to_string())),
    };
    let executor = match (engine.executors)(provider) {
        Ok(executor) => executor,
        Err(message) => return Ok(ReviewOutcome::Unavailable(message)),
    };
    let prompt = build_review_prompt(project, task, &diff, verification);
    let directory = engine.paths.sessions_dir().join(short(run_id));
    std::fs::create_dir_all(&directory)?;
    let stem = format!(
        "{}-review-{}",
        task.key,
        task.continuations + task.attempts + 1
    );
    let log_path = directory.join(format!("{stem}.log"));
    std::fs::write(
        directory.join(format!("{stem}.prompt.md")),
        agent_runner_core::text::redact_secrets(&prompt),
    )?;
    let session = engine.store.create_session(&NewSession {
        project_id: project.id,
        run_id: Some(run_id.to_string()),
        task_id: Some(task.id),
        provider: executor.id().to_string(),
        model: None,
        origin: SessionOrigin::AgentRunner,
        objective: Some(format!("review {} {}", task.key, task.title)),
        attempt: task.attempts + 1,
        log_path: Some(log_path.to_string_lossy().to_string()),
        native_session_id: None,
        start_tree: None,
    })?;
    let request = ExecutionRequest {
        cwd: workspace
            .git
            .as_ref()
            .and_then(|git| git.toplevel().ok())
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(&project.root_path)),
        prompt,
        model: None,
        resume_session: None,
        timeout: Duration::from_secs(30 * 60),
        prompt_file: None,
        allowed_commands: Vec::new(),
        read_only: true,
    };
    let outcome = executor.execute(&request, Some(&log_path), cancel, &mut |_| {}, &mut || {});
    let review = parse_review(outcome.final_message.as_deref());
    engine.store.finish_session(
        &session.id,
        &SessionOutcome {
            status: Some(session_status(&outcome)),
            exit_reason: outcome
                .failure
                .as_ref()
                .map(|f| format!("{}: {}", f.kind.as_str(), f.message)),
            native_session_id: outcome.native_session_id.clone(),
            model: outcome.model.clone(),
            usage: outcome.usage.clone(),
            files_changed: Vec::new(),
            summary: review.as_ref().map(|r| r.summary.clone()),
            end_tree: None,
        },
    )?;
    if let Some(failure) = outcome.failure {
        return Ok(ReviewOutcome::Unavailable(format!(
            "{}: {}",
            failure.kind.as_str(),
            failure.message
        )));
    }
    Ok(match review {
        Some(review) if review.verdict == Verdict::Approve => {
            ReviewOutcome::Approved(review.summary)
        }
        Some(review) => {
            let mut findings = review.findings;
            if findings.is_empty() {
                findings.push(review.summary);
            }
            ReviewOutcome::ChangesRequested(findings)
        }
        None => ReviewOutcome::Unavailable("the reviewer did not return a verdict".into()),
    })
}

#[cfg(test)]
mod tests;
