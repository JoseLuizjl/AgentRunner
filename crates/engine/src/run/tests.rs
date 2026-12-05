use std::collections::VecDeque;
use std::path::Path;
use std::sync::Mutex;

use agent_runner_config::{AppPaths, ProjectConfig, VerificationCommand};
use agent_runner_core::{
    ExecutionMode, Priority, Project, RunBudget, RunScope, RunStatus, TaskStatus,
};
use agent_runner_process::CancelFlag;
use agent_runner_providers::{
    AgentExecutor, Capabilities, ExecutionOutcome, ExecutionRequest, Failure, FailureKind,
    ProviderEvent,
};
use agent_runner_store::{NewProject, NewTask, Store, TaskFilter};
use chrono::Utc;

use super::*;

#[derive(Clone)]
enum Step {
    Complete {
        file: &'static str,
        remove: Option<&'static str>,
    },
    Block(&'static str),
    Silent,
    Limit {
        seconds: i64,
    },
    LimitUnknown,
    Crash,
    Partial {
        file: &'static str,
        contents: &'static str,
    },
    TimeoutWith {
        file: &'static str,
    },
    SilentWith {
        file: &'static str,
    },
    CompleteAfter {
        file: &'static str,
        millis: u64,
    },
    ConflictWithIntegration {
        file: &'static str,
    },
    Claim,
    Say(&'static str),
    Custom {
        file: &'static str,
        message: String,
    },
}

struct FakeAgent {
    steps: Mutex<VecDeque<Step>>,
    prompts: Mutex<Vec<String>>,
}

impl FakeAgent {
    fn new(steps: Vec<Step>) -> Self {
        FakeAgent {
            steps: Mutex::new(steps.into()),
            prompts: Mutex::new(Vec::new()),
        }
    }
}

fn report(status: &str, summary: &str) -> String {
    format!(
        "Finished.\n```agent-runner-result\n{{\"status\":\"{status}\",\"summary\":\"{summary}\",\"blocker\":\"{summary}\"}}\n```"
    )
}

impl AgentExecutor for FakeAgent {
    fn id(&self) -> &str {
        "fake"
    }

    fn display_name(&self) -> &str {
        "Deterministic test agent"
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            headless: true,
            streaming_events: true,
            session_resume: false,
            structured_final_output: true,
            usage_reporting: false,
            rate_limit_events: false,
            cost_reporting: false,
            sandboxing: false,
            permission_modes: false,
            cancellation: true,
            mcp: false,
            hooks: false,
            auth_status: false,
        }
    }

    fn execute(
        &self,
        request: &ExecutionRequest,
        _log_path: Option<&Path>,
        _cancel: &CancelFlag,
        on_event: &mut dyn FnMut(&ProviderEvent),
        _on_tick: &mut dyn FnMut(),
    ) -> ExecutionOutcome {
        self.prompts
            .lock()
            .expect("prompts")
            .push(request.prompt.clone());
        let step = self
            .steps
            .lock()
            .expect("steps")
            .pop_front()
            .unwrap_or(Step::Silent);
        match step {
            Step::Complete { file, remove } => {
                std::fs::write(request.cwd.join(file), "content").expect("write");
                if let Some(remove) = remove {
                    let _ = std::fs::remove_file(request.cwd.join(remove));
                }
                on_event(&ProviderEvent::FileChanged {
                    path: file.to_string(),
                });
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some(report("completed", &format!("wrote {file}"))),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::Custom { file, message } => {
                std::fs::write(request.cwd.join(file), "content").expect("write");
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some(message),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::Block(reason) => ExecutionOutcome {
                succeeded: true,
                final_message: Some(report("blocked", reason)),
                ..ExecutionOutcome::default()
            },
            Step::SilentWith { file } => {
                std::fs::write(request.cwd.join(file), "content").expect("write");
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some("I'll continue with the next part.".into()),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::ConflictWithIntegration { file } => {
                std::fs::write(
                    request.cwd.join(file),
                    "from the task
",
                )
                .expect("write");
                let integration = request.cwd.parent().expect("parent").join("integration");
                std::fs::write(
                    integration.join(file),
                    "from someone else
",
                )
                .expect("write");
                git(&integration, &["add", file]);
                git(&integration, &["commit", "-q", "-m", "concurrent change"]);
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some(report("completed", &format!("wrote {file}"))),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::CompleteAfter { file, millis } => {
                std::thread::sleep(std::time::Duration::from_millis(millis));
                std::fs::write(request.cwd.join(file), "content").expect("write");
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some(report("completed", &format!("wrote {file}"))),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::Say(text) => ExecutionOutcome {
                succeeded: true,
                final_message: Some(text.to_string()),
                ..ExecutionOutcome::default()
            },
            Step::Claim => ExecutionOutcome {
                succeeded: true,
                final_message: Some(report("completed", "this already works")),
                ..ExecutionOutcome::default()
            },
            Step::Silent => ExecutionOutcome {
                succeeded: true,
                final_message: Some("I looked around.".into()),
                ..ExecutionOutcome::default()
            },
            Step::Limit { seconds } => ExecutionOutcome {
                failure: Some(Failure {
                    kind: FailureKind::UsageLimit,
                    message: "five_hour limit rejected".into(),
                    retry_at: Some(Utc::now() + chrono::Duration::seconds(seconds)),
                }),
                ..ExecutionOutcome::default()
            },
            Step::LimitUnknown => ExecutionOutcome {
                failure: Some(Failure {
                    kind: FailureKind::UsageLimit,
                    message: "usage limit reached".into(),
                    retry_at: None,
                }),
                ..ExecutionOutcome::default()
            },
            Step::Partial { file, contents } => {
                std::fs::write(request.cwd.join(file), contents).expect("write");
                ExecutionOutcome {
                    succeeded: true,
                    final_message: Some(report("partial", &format!("wrote {file}; more remains"))),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::TimeoutWith { file } => {
                std::fs::write(request.cwd.join(file), "content").expect("write");
                ExecutionOutcome {
                    failure: Some(Failure {
                        kind: FailureKind::Timeout,
                        message: "session exceeded its time limit".into(),
                        retry_at: None,
                    }),
                    files_touched: vec![file.to_string()],
                    ..ExecutionOutcome::default()
                }
            }
            Step::Crash => ExecutionOutcome {
                failure: Some(Failure {
                    kind: FailureKind::Crash,
                    message: "agent exited unexpectedly".into(),
                    retry_at: None,
                }),
                ..ExecutionOutcome::default()
            },
        }
    }
}

struct Harness {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
    paths: AppPaths,
    store: Store,
    project: Project,
}

fn harness(gates: Vec<VerificationCommand>) -> Harness {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).expect("mkdir");
    let paths = AppPaths::rooted(&dir.path().join("home"));
    let mut store = Store::open(&paths.database()).expect("store");
    let project = store
        .insert_project(&NewProject {
            name: "Loop".into(),
            root_path: root.to_string_lossy().to_string(),
            ..NewProject::default()
        })
        .expect("project");
    if !gates.is_empty() {
        let hash = ProjectConfig {
            verify: gates,
            ..ProjectConfig::default()
        }
        .save_to(&ProjectConfig::repository_path(&root))
        .expect("config");
        store
            .set_trusted_config_hash(project.id, Some(&hash))
            .expect("trust");
    }
    Harness {
        _dir: dir,
        root,
        paths,
        store,
        project,
    }
}

fn add_task(
    h: &mut Harness,
    title: &str,
    priority: Priority,
    depends_on: Option<i64>,
    max_attempts: u32,
) -> i64 {
    let mut task = NewTask::titled(title);
    task.priority = priority;
    task.max_attempts = max_attempts;
    let task = h.store.create_task(h.project.id, &task).expect("task");
    if let Some(dependency) = depends_on {
        h.store
            .add_dependency(task.id, dependency)
            .expect("dependency");
    }
    task.id
}

fn absent_gate(file: &str) -> VerificationCommand {
    let run = if cfg!(windows) {
        format!("if exist {file} (exit 1) else (exit 0)")
    } else {
        format!("test ! -f {file}")
    };
    VerificationCommand {
        name: "check".into(),
        run,
        timeout_minutes: 1,
        required: true,
    }
}

fn run_with(
    h: &mut Harness,
    agent: FakeAgent,
    options: DriveOptions,
    budget: RunBudget,
) -> (Run, Vec<Notice>, Vec<String>) {
    run_scoped(h, agent, options, budget, RunScope::default())
}

fn run_scoped(
    h: &mut Harness,
    agent: FakeAgent,
    options: DriveOptions,
    budget: RunBudget,
    scope: RunScope,
) -> (Run, Vec<Notice>, Vec<String>) {
    run_mode(h, agent, options, budget, scope, ExecutionMode::Task)
}

fn run_mode(
    h: &mut Harness,
    agent: FakeAgent,
    options: DriveOptions,
    budget: RunBudget,
    scope: RunScope,
    mode: ExecutionMode,
) -> (Run, Vec<Notice>, Vec<String>) {
    let request = RunRequest {
        provider: "fake".into(),
        scope,
        budget,
        workflow: "default".into(),
        mode,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    let agent = std::sync::Arc::new(agent);
    let factory_agent = agent.clone();
    let factory = move |_name: &str| -> Result<Box<dyn AgentExecutor>, String> {
        Ok(Box::new(Shared(factory_agent.clone())))
    };
    let mut notices = Vec::new();
    let mut notify = |notice: &Notice| notices.push(notice.clone());
    let finished = {
        let mut engine = Engine {
            store: &mut h.store,
            paths: &h.paths,
            executors: &factory,
            notify: &mut notify,
        };
        drive(&mut engine, &run.id, &options).expect("drive")
    };
    let prompts = agent.prompts.lock().expect("prompts").clone();
    (finished, notices, prompts)
}

struct Shared(std::sync::Arc<FakeAgent>);

impl AgentExecutor for Shared {
    fn id(&self) -> &str {
        self.0.id()
    }
    fn display_name(&self) -> &str {
        self.0.display_name()
    }
    fn capabilities(&self) -> Capabilities {
        self.0.capabilities()
    }
    fn execute(
        &self,
        request: &ExecutionRequest,
        log: Option<&Path>,
        cancel: &CancelFlag,
        on_event: &mut dyn FnMut(&ProviderEvent),
        on_tick: &mut dyn FnMut(),
    ) -> ExecutionOutcome {
        self.0.execute(request, log, cancel, on_event, on_tick)
    }
}

fn status(h: &Harness, id: i64) -> TaskStatus {
    h.store.task(id).expect("task").status
}

#[test]
fn scenario_c_executes_dependent_tasks_with_verification_and_retry() {
    let mut h = harness(vec![absent_gate("broken.flag")]);
    std::fs::write(h.root.join("broken.flag"), "x").expect("flag");
    let schema = add_task(&mut h, "Schema", Priority::Low, None, 3);
    let api = add_task(&mut h, "API", Priority::Critical, Some(schema), 3);
    let docs = add_task(&mut h, "Docs", Priority::Medium, Some(api), 3);
    let agent = FakeAgent::new(vec![
        Step::Complete {
            file: "schema.sql",
            remove: None,
        },
        Step::Complete {
            file: "schema.sql",
            remove: Some("broken.flag"),
        },
        Step::Complete {
            file: "api.rs",
            remove: None,
        },
        Step::Complete {
            file: "README.md",
            remove: None,
        },
    ]);
    let options = DriveOptions {
        wait_for_limits: true,
        retry_base: chrono::Duration::milliseconds(200),
        ..DriveOptions::default()
    };
    let (run, notices, prompts) = run_with(&mut h, agent, options, RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    assert_eq!(run.exit_reason, Some(ExitReason::ScopeComplete));
    for id in [schema, api] {
        let task = h.store.task(id).expect("task");
        assert_eq!(task.status, TaskStatus::Completed);
        assert_eq!(task.completion_source, Some(CompletionSource::Verified));
    }
    let docs_task = h.store.task(docs).expect("task");
    assert_eq!(docs_task.status, TaskStatus::Completed);
    assert_eq!(
        docs_task.completion_source,
        Some(CompletionSource::AgentReported),
        "gates are skipped when only documentation changed"
    );
    let schema_task = h.store.task(schema).expect("task");
    assert_eq!(
        schema_task.attempts, 0,
        "a session that made changes continues"
    );
    assert_eq!(schema_task.continuations, 1);
    assert_eq!(prompts.len(), 4);
    assert!(
        prompts[1].contains("Continuing earlier work") && prompts[1].contains("broken.flag"),
        "the continuation prompt must carry the failing gate: {}",
        prompts[1]
    );
    assert!(prompts[0].contains("-1: Schema"));
    let verifications = h
        .store
        .verifications(h.project.id, Some(schema), 10)
        .expect("verifications");
    assert_eq!(verifications.iter().filter(|v| !v.passed).count(), 1);
    assert!(
        h.store
            .checkpoints(h.project.id, None, 10)
            .expect("checkpoints")
            .len()
            >= 4
    );
}

#[test]
fn agent_claims_without_evidence_do_not_complete_tasks() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Vague", Priority::High, None, 1);
    let (run, _, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Silent]),
        DriveOptions::default(),
        RunBudget::default(),
    );
    assert_eq!(status(&h, task), TaskStatus::Failed);
    assert_eq!(run.exit_reason, Some(ExitReason::NoActionableTasks));
}

#[test]
fn completion_without_gates_is_marked_agent_reported() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Small fix", Priority::High, None, 2);
    run_with(
        &mut h,
        FakeAgent::new(vec![Step::Complete {
            file: "fix.txt",
            remove: None,
        }]),
        DriveOptions::default(),
        RunBudget::default(),
    );
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.completion_source,
        Some(CompletionSource::AgentReported)
    );
}

#[test]
fn scenario_e_usage_limit_waits_and_resumes_without_consuming_attempts() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Limited", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::Limit { seconds: 1 },
        Step::Complete {
            file: "done.txt",
            remove: None,
        },
    ]);
    let (run, notices, _) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed);
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempts, 0);
    assert!(notices.iter().any(|n| matches!(
        n,
        Notice::Waiting {
            detached: false,
            ..
        }
    )));
}

#[test]
fn usage_limit_detaches_into_waiting_state_for_the_daemon() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Limited", Priority::High, None, 1);
    let options = DriveOptions {
        wait_for_limits: false,
        ..DriveOptions::default()
    };
    let (run, _, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Limit { seconds: 3600 }]),
        options,
        RunBudget::default(),
    );
    assert_eq!(run.status, RunStatus::Waiting);
    assert!(run.resume_at.is_some_and(|at| at > Utc::now()));
    assert_eq!(status(&h, task), TaskStatus::Pending);
    assert!(h.store.due_runs(Utc::now(), None).expect("due").is_empty());
    assert_eq!(
        h.store
            .due_runs(Utc::now() + chrono::Duration::hours(2), None)
            .expect("due")
            .len(),
        1
    );
}

#[test]
fn blocked_tasks_do_not_stop_independent_work() {
    let mut h = harness(vec![]);
    let blocked = add_task(&mut h, "Needs credentials", Priority::Critical, None, 2);
    let dependent = add_task(
        &mut h,
        "Uses credentials",
        Priority::Critical,
        Some(blocked),
        2,
    );
    let independent = add_task(&mut h, "Independent", Priority::Low, None, 2);
    let agent = FakeAgent::new(vec![
        Step::Block("needs an API key"),
        Step::Complete {
            file: "ok.txt",
            remove: None,
        },
    ]);
    let (run, _, _) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(status(&h, blocked), TaskStatus::Blocked);
    assert_eq!(status(&h, dependent), TaskStatus::Pending);
    assert_eq!(status(&h, independent), TaskStatus::Completed);
    assert_eq!(run.exit_reason, Some(ExitReason::NoActionableTasks));
    let events = h
        .store
        .recent_events(Some(h.project.id), None, 50)
        .expect("events");
    assert!(
        events
            .iter()
            .any(|e| e.kind == "task.blocked" && e.task_id == Some(blocked)),
        "blocking a task is recorded as an event"
    );
}

#[test]
fn stops_when_no_progress_is_made() {
    let mut h = harness(vec![]);
    for index in 0..5 {
        add_task(&mut h, &format!("Task {index}"), Priority::Medium, None, 1);
    }
    let agent = FakeAgent::new(vec![
        Step::Crash,
        Step::Crash,
        Step::Crash,
        Step::Crash,
        Step::Crash,
    ]);
    let (run, _, prompts) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(run.exit_reason, Some(ExitReason::NoProgress));
    assert_eq!(prompts.len(), 3);
}

#[test]
fn scenario_d_recovers_work_left_by_a_crashed_run() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Interrupted", Priority::High, None, 2);
    assert!(
        h.store
            .acquire_lease(
                task,
                "dead-run",
                Utc::now() - chrono::Duration::minutes(1),
                None
            )
            .expect("lease")
    );
    assert_eq!(status(&h, task), TaskStatus::Running);
    let (run, _, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Complete {
            file: "resumed.txt",
            remove: None,
        }]),
        DriveOptions::default(),
        RunBudget::default(),
    );
    assert_eq!(run.status, RunStatus::Completed);
    assert_eq!(status(&h, task), TaskStatus::Completed);
    let history = h.store.task_history(task).expect("history");
    assert!(history.iter().any(|entry| entry.actor == "recovery"));
}

#[test]
fn a_running_run_cannot_be_driven_twice() {
    let mut h = harness(vec![]);
    add_task(&mut h, "Once", Priority::High, None, 1);
    let request = RunRequest {
        provider: "fake".into(),
        scope: RunScope::default(),
        budget: RunBudget::default(),
        workflow: "default".into(),
        mode: agent_runner_core::ExecutionMode::Task,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    assert!(
        h.store
            .claim_run(&run.id, 1, Utc::now() - STALE_AFTER)
            .expect("claim")
    );
    let factory = |_: &str| -> Result<Box<dyn AgentExecutor>, String> { Err("unused".into()) };
    let mut notify = |_: &Notice| {};
    let mut engine = Engine {
        store: &mut h.store,
        paths: &h.paths,
        executors: &factory,
        notify: &mut notify,
    };
    let error = drive(&mut engine, &run.id, &DriveOptions::default()).expect_err("duplicate");
    assert!(error.to_string().contains("another process"));
}

#[test]
fn untrusted_configuration_stops_before_executing() {
    let mut h = harness(vec![]);
    ProjectConfig {
        verify: vec![absent_gate("x")],
        ..ProjectConfig::default()
    }
    .save_to(&ProjectConfig::repository_path(&h.root))
    .expect("config");
    let task = add_task(&mut h, "Guarded", Priority::High, None, 1);
    let (run, _, prompts) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Complete {
            file: "a",
            remove: None,
        }]),
        DriveOptions::default(),
        RunBudget::default(),
    );
    assert_eq!(run.exit_reason, Some(ExitReason::PermissionRequired));
    assert!(prompts.is_empty());
    assert_eq!(status(&h, task), TaskStatus::Pending);
    let open = h
        .store
        .list_tasks(h.project.id, &TaskFilter::default())
        .expect("tasks");
    assert!(open.iter().all(|t| t.lease_owner.is_none()));
}

#[test]
fn retries_keep_the_original_baseline_so_task_edits_still_count() {
    if agent_runner_process::find_executable("git").is_none() {
        return;
    }
    let mut h = harness(vec![]);
    let git = |args: &[&str]| {
        agent_runner_process::run(
            &agent_runner_process::ProcessSpec::new("git")
                .args(args.iter().copied())
                .cwd(&h.root),
        )
        .expect("git");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    git(&["config", "commit.gpgsign", "false"]);
    std::fs::write(h.root.join("README.md"), "base").expect("write");
    git(&["add", "README.md"]);
    git(&["commit", "-q", "-m", "base"]);
    std::fs::write(h.root.join("broken.flag"), "pre-existing").expect("flag");
    let config = ProjectConfig {
        verify: vec![absent_gate("broken.flag")],
        execution: agent_runner_config::ExecutionConfig {
            require_changes: true,
            ..Default::default()
        },
        ..ProjectConfig::default()
    };
    let hash = config
        .save_to(&ProjectConfig::repository_path(&h.root))
        .expect("config");
    h.store
        .set_trusted_config_hash(h.project.id, Some(&hash))
        .expect("trust");
    let task = add_task(&mut h, "Fix it", Priority::High, None, 3);
    let agent = FakeAgent::new(vec![
        Step::Complete {
            file: "work.txt",
            remove: None,
        },
        Step::Complete {
            file: "work.txt",
            remove: Some("broken.flag"),
        },
    ]);
    let options = DriveOptions {
        retry_base: chrono::Duration::milliseconds(100),
        ..DriveOptions::default()
    };
    let (run, notices, _) = run_with(&mut h, agent, options, RunBudget::default());
    assert_eq!(status(&h, task), TaskStatus::Completed, "{notices:?}");
    assert_eq!(run.exit_reason, Some(ExitReason::ScopeComplete));
}

fn git(root: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repository(root: &Path) {
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.email", "test@example.com"]);
    git(root, &["config", "user.name", "Test"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    std::fs::write(root.join("a.txt"), "content").expect("write");
    git(root, &["add", "a.txt"]);
    git(root, &["commit", "-q", "-m", "initial"]);
}

#[test]
fn partial_sessions_continue_the_same_task_until_it_is_done() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Large feature", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::Partial {
            file: "part1.txt",
            contents: "one",
        },
        Step::TimeoutWith { file: "part2.txt" },
        Step::Complete {
            file: "part3.txt",
            remove: None,
        },
    ]);
    let budget = RunBudget {
        max_consecutive_no_progress: 1,
        ..RunBudget::default()
    };
    let (run, notices, prompts) = run_with(&mut h, agent, DriveOptions::default(), budget);
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    assert_eq!(run.exit_reason, Some(ExitReason::ScopeComplete));
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.attempts, 0);
    assert_eq!(task.continuations, 2);
    assert_eq!(prompts.len(), 3);
    assert!(
        prompts[1].contains("wrote part1.txt; more remains"),
        "{}",
        prompts[1]
    );
    assert!(prompts[1].contains("part1.txt"));
    assert!(
        prompts[2].contains("ended early (timeout)"),
        "{}",
        prompts[2]
    );
    assert_eq!(
        notices
            .iter()
            .filter(|n| matches!(n, Notice::TaskContinued { .. }))
            .count(),
        2
    );
    let sessions = h
        .store
        .list_sessions(Some(h.project.id), 10)
        .expect("sessions");
    let logs: std::collections::HashSet<_> = sessions
        .iter()
        .filter_map(|session| session.log_path.clone())
        .collect();
    assert_eq!(logs.len(), 3, "each session keeps its own log: {logs:?}");
    let prompt_files = std::fs::read_dir(h.paths.sessions_dir().join(short(&run.id)))
        .expect("session dir")
        .filter(|entry| {
            entry
                .as_ref()
                .is_ok_and(|e| e.file_name().to_string_lossy().ends_with(".prompt.md"))
        })
        .count();
    assert_eq!(prompt_files, 3);
}

#[test]
fn continuations_are_bounded_and_then_count_as_attempts() {
    let mut h = harness(vec![]);
    let mut config = ProjectConfig::default();
    config.execution.max_continuations = 1;
    let hash = config
        .save_to(&ProjectConfig::repository_path(&h.root))
        .expect("config");
    h.store
        .set_trusted_config_hash(h.project.id, Some(&hash))
        .expect("trust");
    let task = add_task(&mut h, "Endless", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::Partial {
            file: "a.txt",
            contents: "one",
        },
        Step::Partial {
            file: "b.txt",
            contents: "two",
        },
        Step::Partial {
            file: "c.txt",
            contents: "three",
        },
    ]);
    let (run, notices, prompts) =
        run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Failed, "{notices:?}");
    assert_eq!(task.continuations, 1);
    assert_eq!(task.attempts, 1);
    assert_eq!(
        prompts.len(),
        2,
        "no session runs after the limits are reached"
    );
    assert_eq!(run.exit_reason, Some(ExitReason::NoActionableTasks));
}

#[test]
fn progress_is_measured_by_repository_content_not_claims() {
    let mut h = harness(vec![]);
    init_repository(&h.root);
    let task = add_task(&mut h, "Needs real work", Priority::High, None, 2);
    let agent = FakeAgent::new(vec![
        Step::Partial {
            file: "a.txt",
            contents: "content",
        },
        Step::Partial {
            file: "b.txt",
            contents: "new",
        },
        Step::Complete {
            file: "c.txt",
            remove: None,
        },
    ]);
    let options = DriveOptions {
        retry_base: chrono::Duration::milliseconds(100),
        ..DriveOptions::default()
    };
    let (run, notices, _) = run_with(&mut h, agent, options, RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.attempts, 1,
        "rewriting identical content is not progress"
    );
    assert_eq!(task.continuations, 1);
}

#[test]
fn waits_with_a_stated_reset_never_exhaust_the_wait_budget() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Limited", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::Limit { seconds: 1 },
        Step::Limit { seconds: 1 },
        Step::Complete {
            file: "done.txt",
            remove: None,
        },
    ]);
    let options = DriveOptions {
        max_usage_limit_waits: 0,
        ..DriveOptions::default()
    };
    let (run, notices, _) = run_with(&mut h, agent, options, RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    assert_eq!(status(&h, task), TaskStatus::Completed);
}

#[test]
fn waits_without_a_stated_reset_are_bounded() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Limited", Priority::High, None, 1);
    let options = DriveOptions {
        max_usage_limit_waits: 0,
        ..DriveOptions::default()
    };
    let (run, _, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::LimitUnknown]),
        options,
        RunBudget::default(),
    );
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.exit_reason, Some(ExitReason::UsageLimit));
    assert_eq!(status(&h, task), TaskStatus::Pending);
    assert_eq!(h.store.task(task).expect("task").attempts, 0);
}

#[test]
fn interrupted_runs_are_resumed_a_bounded_number_of_times() {
    let mut h = harness(vec![]);
    let request = RunRequest {
        provider: "fake".into(),
        scope: RunScope::default(),
        budget: RunBudget::default(),
        workflow: "default".into(),
        mode: agent_runner_core::ExecutionMode::Task,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    assert!(h.store.claim_run(&run.id, 1, Utc::now()).expect("claim"));
    h.store
        .mark_stale_runs_interrupted(Utc::now() + chrono::Duration::minutes(1))
        .expect("interrupt");
    assert_eq!(h.store.due_runs(Utc::now(), None).expect("due").len(), 0);
    assert_eq!(h.store.due_runs(Utc::now(), Some(3)).expect("due").len(), 1);
    h.store.set_run_auto_resumes(&run.id, 3).expect("count");
    assert_eq!(h.store.due_runs(Utc::now(), Some(3)).expect("due").len(), 0);
}

#[test]
fn sessions_that_stop_without_a_report_are_continued_not_completed() {
    let mut h = harness(vec![]);
    let task = add_task(&mut h, "Unreported", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::SilentWith { file: "half.txt" },
        Step::Complete {
            file: "rest.txt",
            remove: None,
        },
    ]);
    let (run, notices, _) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(task).expect("task");
    assert_eq!(task.continuations, 1);
    assert_eq!(
        task.completion_source,
        Some(CompletionSource::AgentReported)
    );
}

#[test]
fn passing_gates_alone_never_complete_an_untouched_task() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let silent = add_task(&mut h, "Silent", Priority::High, None, 1);
    let options = DriveOptions {
        retry_base: chrono::Duration::milliseconds(100),
        ..DriveOptions::default()
    };
    let (run, notices, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Silent]),
        options,
        RunBudget::default(),
    );
    let task = h.store.task(silent).expect("task");
    assert_eq!(task.status, TaskStatus::Failed, "{notices:?}");
    assert_eq!(task.completion_source, None);
    assert_eq!(run.exit_reason, Some(ExitReason::NoActionableTasks));
}

#[test]
fn claimed_completion_without_changes_is_not_marked_verified() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let claimed = add_task(&mut h, "Already done", Priority::High, None, 1);
    let (run, notices, _) = run_with(
        &mut h,
        FakeAgent::new(vec![Step::Claim]),
        DriveOptions::default(),
        RunBudget::default(),
    );
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(claimed).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.completion_source,
        Some(CompletionSource::AgentReported)
    );
}

#[test]
fn edits_to_files_that_were_already_dirty_count_as_work() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    std::fs::write(h.root.join("a.txt"), "edited before the run").expect("dirty");
    let task = add_task(&mut h, "Finish the edit", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![Step::SilentWith { file: "a.txt" }]);
    let (run, notices, _) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.completion_source, Some(CompletionSource::Verified));
}

#[test]
fn agents_receive_the_original_prompt_while_the_saved_copy_is_redacted() {
    let mut h = harness(vec![]);
    let mut task = NewTask::titled("Rotate the key");
    task.description =
        Some("Use token ghp_abcdefghijklmnopqrstuvwxyz0123456789 for the call".into());
    let id = h.store.create_task(h.project.id, &task).expect("task").id;
    let agent = FakeAgent::new(vec![Step::Complete {
        file: "done.txt",
        remove: None,
    }]);
    let (run, _, prompts) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(status(&h, id), TaskStatus::Completed);
    assert!(prompts[0].contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
    let directory = h.paths.sessions_dir().join(short(&run.id));
    let files: Vec<String> = std::fs::read_dir(&directory)
        .expect("dir")
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().to_string()))
        .collect();
    assert!(
        !files.iter().any(|f| f.ends_with(".input.md")),
        "the agent input is removed: {files:?}"
    );
    let saved = files
        .iter()
        .find(|f| f.ends_with(".prompt.md"))
        .expect("prompt file");
    let text = std::fs::read_to_string(directory.join(saved)).expect("read");
    assert!(!text.contains("ghp_abcdefghijklmnopqrstuvwxyz0123456789"));
}

fn git_output(root: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .expect("git");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

#[test]
fn isolated_runs_work_in_their_own_worktree_and_merge_verified_tasks() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let first = add_task(&mut h, "Schema", Priority::High, None, 1);
    let second = add_task(&mut h, "API", Priority::High, Some(first), 1);
    let agent = FakeAgent::new(vec![
        Step::Partial {
            file: "schema.sql",
            contents: "create table users;",
        },
        Step::Complete {
            file: "schema2.sql",
            remove: None,
        },
        Step::Complete {
            file: "api.rs",
            remove: None,
        },
    ]);
    let scope = RunScope {
        worktree_slot: Some(1),
        ..RunScope::default()
    };
    let (run, notices, prompts) = run_scoped(
        &mut h,
        agent,
        DriveOptions::default(),
        RunBudget::default(),
        scope,
    );
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    for id in [first, second] {
        let task = h.store.task(id).expect("task");
        assert_eq!(task.status, TaskStatus::Completed);
        assert_eq!(task.completion_source, Some(CompletionSource::Verified));
    }
    assert!(prompts[1].contains("Continuing earlier work"));
    for file in ["schema.sql", "schema2.sql", "api.rs"] {
        assert!(
            !h.root.join(file).exists(),
            "{file} must not appear in the user's checkout"
        );
    }
    assert_eq!(
        git_output(
            &h.root,
            &["status", "--porcelain", "--", ".", ":!.agent-runner"]
        ),
        "",
        "the user's checkout is unchanged"
    );
    let target = run.scope.target_branch.clone().expect("target branch");
    assert!(target.starts_with("feat/"), "named by convention: {target}");
    let merged = git_output(&h.root, &["ls-tree", "-r", "--name-only", &target]);
    for file in ["schema.sql", "schema2.sql", "api.rs"] {
        assert!(
            merged.lines().any(|line| line == file),
            "{file} missing from {target}: {merged}"
        );
    }
    let log = git_output(&h.root, &["log", "--format=%s", &target]);
    assert!(log.contains("feat: schema"), "{log}");
    assert!(log.contains("feat: api"), "{log}");
    assert!(
        !log.contains("wip("),
        "session checkpoints are squashed: {log}"
    );
    assert_eq!(
        git_output(&h.root, &["branch", "--list", "agent-runner/*"]),
        "",
        "no Agent Runner branches are created"
    );
    assert_eq!(
        git_output(&h.root, &["for-each-ref", "refs/agent-runner/"]),
        "",
        "task refs are removed once their work is committed"
    );
    let sessions = h.store.list_sessions(None, 20).expect("sessions");
    let api = sessions
        .iter()
        .find(|s| s.objective.as_deref().is_some_and(|o| o.contains("API")))
        .expect("API session");
    let diff = crate::diff::session_diff(&h.store, api, 100_000).expect("diff");
    assert!(diff.unavailable.is_none(), "{:?}", diff.unavailable);
    let paths: Vec<&str> = diff.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["api.rs"], "only the session's own change");
}

#[test]
fn parallel_isolated_runs_split_independent_tasks() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let left = add_task(&mut h, "Left", Priority::High, None, 1);
    let right = add_task(&mut h, "Right", Priority::High, None, 1);
    let database = h.paths.database();
    let paths = h.paths.clone();
    let project = h.project.clone();
    let workers: Vec<_> = [(1u32, "slot-one.txt"), (2u32, "slot-two.txt")]
        .into_iter()
        .map(|(slot, file)| {
            let database = database.clone();
            let paths = paths.clone();
            let project = project.clone();
            std::thread::spawn(move || {
                let mut store = Store::open(&database).expect("store");
                let request = RunRequest {
                    provider: "fake".into(),
                    scope: RunScope {
                        worktree_slot: Some(slot),
                        ..RunScope::default()
                    },
                    budget: RunBudget::default(),
                    workflow: "default".into(),
                    mode: agent_runner_core::ExecutionMode::Task,
                    allow_provider_fallback: false,
                };
                let run = create_run(&mut store, &project, &request).expect("run");
                let agent = std::sync::Arc::new(FakeAgent::new(vec![Step::CompleteAfter {
                    file,
                    millis: 1_500,
                }]));
                let factory = move |_name: &str| -> Result<Box<dyn AgentExecutor>, String> {
                    Ok(Box::new(Shared(agent.clone())))
                };
                let mut notify = |_: &Notice| {};
                let mut engine = Engine {
                    store: &mut store,
                    paths: &paths,
                    executors: &factory,
                    notify: &mut notify,
                };
                drive(&mut engine, &run.id, &DriveOptions::default()).expect("drive")
            })
        })
        .collect();
    for worker in workers {
        let run = worker.join().expect("worker");
        let finished = h
            .store
            .recent_events(Some(h.project.id), None, 50)
            .expect("events")
            .into_iter()
            .filter(|e| e.kind == "run.finished" && e.run_id.as_deref() == Some(run.id.as_str()))
            .map(|e| e.message)
            .collect::<Vec<_>>();
        assert_ne!(run.status, RunStatus::Failed, "{finished:?}");
    }
    for id in [left, right] {
        assert_eq!(status(&h, id), TaskStatus::Completed);
    }
    let sessions = h
        .store
        .list_sessions(Some(h.project.id), 10)
        .expect("sessions");
    assert_eq!(sessions.len(), 2, "each task ran exactly once");
    let targets: std::collections::BTreeSet<String> = h
        .store
        .list_runs(Some(h.project.id), &[], 10)
        .expect("runs")
        .into_iter()
        .filter_map(|run| run.scope.target_branch)
        .collect();
    assert_eq!(
        targets.len(),
        1,
        "parallel runs share one branch: {targets:?}"
    );
    let target = targets.into_iter().next().expect("target");
    let merged = git_output(&h.root, &["ls-tree", "-r", "--name-only", &target]);
    assert!(
        merged.contains("slot-one.txt") && merged.contains("slot-two.txt"),
        "{merged}"
    );
}

#[test]
fn sessions_of_a_crashed_run_are_marked_interrupted() {
    let mut h = harness(vec![]);
    let request = RunRequest {
        provider: "fake".into(),
        scope: RunScope::default(),
        budget: RunBudget::default(),
        workflow: "default".into(),
        mode: agent_runner_core::ExecutionMode::Task,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    assert!(h.store.claim_run(&run.id, 1, Utc::now()).expect("claim"));
    let session = h
        .store
        .create_session(&NewSession {
            project_id: h.project.id,
            run_id: Some(run.id.clone()),
            task_id: None,
            provider: "fake".into(),
            model: None,
            origin: SessionOrigin::AgentRunner,
            objective: None,
            attempt: 1,
            log_path: None,
            native_session_id: None,
            start_tree: None,
        })
        .expect("session");
    let recovered =
        recover_runs_stale_before(&mut h.store, Utc::now() + chrono::Duration::minutes(1))
            .expect("recover");
    assert_eq!(recovered.len(), 1);
    let session = h
        .store
        .list_sessions(Some(h.project.id), 10)
        .expect("sessions")
        .into_iter()
        .find(|s| s.id == session.id)
        .expect("session");
    assert_eq!(session.status, SessionStatus::Interrupted);
    assert!(session.ended_at.is_some());
}

#[test]
fn a_merge_conflict_blocks_the_task_instead_of_completing_it() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let task = add_task(&mut h, "Edit shared file", Priority::High, None, 1);
    let scope = RunScope {
        worktree_slot: Some(1),
        ..RunScope::default()
    };
    let (run, notices, _) = run_scoped(
        &mut h,
        FakeAgent::new(vec![Step::ConflictWithIntegration { file: "shared.txt" }]),
        DriveOptions::default(),
        RunBudget::default(),
        scope,
    );
    assert_ne!(run.status, RunStatus::Failed, "{notices:?}");
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Blocked);
    assert_eq!(task.completion_source, None);
    assert!(
        task.blocked_reason
            .is_some_and(|r| r.contains("shared.txt"))
    );
    assert!(
        !git_output(
            &h.root,
            &[
                "rev-parse",
                "--verify",
                "--quiet",
                "refs/agent-runner/tasks/loo-1"
            ]
        )
        .is_empty(),
        "the conflicting work stays saved under the task ref"
    );
    assert_eq!(
        git_output(&h.root, &["branch", "--list", "agent-runner/*"]),
        ""
    );
}

#[test]
fn unfinished_tasks_can_move_to_another_worktree() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let task = add_task(&mut h, "Two sessions", Priority::High, None, 1);
    let first = RunScope {
        worktree_slot: Some(1),
        ..RunScope::default()
    };
    let budget = RunBudget {
        max_iterations: Some(1),
        ..RunBudget::default()
    };
    run_scoped(
        &mut h,
        FakeAgent::new(vec![Step::Partial {
            file: "part1.txt",
            contents: "one",
        }]),
        DriveOptions::default(),
        budget,
        first,
    );
    assert_eq!(status(&h, task), TaskStatus::Pending);
    let other = create_run(
        &mut h.store,
        &h.project,
        &RunRequest {
            provider: "fake".into(),
            scope: RunScope::default(),
            budget: RunBudget::default(),
            workflow: "default".into(),
            mode: agent_runner_core::ExecutionMode::Task,
            allow_provider_fallback: false,
        },
    )
    .expect("other run");
    assert!(h.store.claim_run(&other.id, 1, Utc::now()).expect("claim"));
    let holder = isolation::SlotGuard::acquire(&h.paths, &h.project, &other.id, 1, |_| true)
        .expect("hold slot 1");
    let second = RunScope {
        worktree_slot: Some(1),
        ..RunScope::default()
    };
    let (run, notices, prompts) = run_scoped(
        &mut h,
        FakeAgent::new(vec![Step::Complete {
            file: "part2.txt",
            remove: None,
        }]),
        DriveOptions::default(),
        RunBudget::default(),
        second,
    );
    drop(holder);
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    assert_eq!(run.scope.worktree_slot, Some(2), "slot 1 was taken");
    assert!(prompts[0].contains("Continuing earlier work"));
    let target = run.scope.target_branch.clone().expect("target");
    let merged = git_output(&h.root, &["ls-tree", "-r", "--name-only", &target]);
    assert!(
        merged.contains("part1.txt") && merged.contains("part2.txt"),
        "{merged}"
    );
}

#[test]
fn worktree_slots_are_exclusive_and_reclaimed_from_dead_runs() {
    let h = harness(vec![]);
    let a = isolation::SlotGuard::acquire(&h.paths, &h.project, "run-a", 1, |_| true).expect("a");
    let b = isolation::SlotGuard::acquire(&h.paths, &h.project, "run-b", 1, |_| true).expect("b");
    assert_eq!((a.slot, b.slot), (1, 2));
    drop(a);
    let c = isolation::SlotGuard::acquire(&h.paths, &h.project, "run-c", 1, |_| true).expect("c");
    assert_eq!(c.slot, 1);
    let stale =
        isolation::SlotGuard::acquire(&h.paths, &h.project, "run-d", 2, |holder| holder != "run-b")
            .expect("d");
    assert_eq!(
        stale.slot, 2,
        "a slot held by a run that is no longer active is reused"
    );
    drop((b, c, stale));
}

#[test]
fn a_reviewer_can_send_verified_work_back_before_completion() {
    let mut h = harness(vec![]);
    init_repository(&h.root);
    let config = ProjectConfig {
        verify: vec![absent_gate("never.flag")],
        review: Some(agent_runner_config::ReviewConfig {
            provider: "reviewer".into(),
        }),
        ..ProjectConfig::default()
    };
    let hash = config
        .save_to(&ProjectConfig::repository_path(&h.root))
        .expect("config");
    h.store
        .set_trusted_config_hash(h.project.id, Some(&hash))
        .expect("trust");
    let mut task = NewTask::titled("Parse dates");
    task.acceptance_criteria = vec!["Invalid dates are rejected".into()];
    let id = h.store.create_task(h.project.id, &task).expect("task").id;

    let implementer = std::sync::Arc::new(FakeAgent::new(vec![
        Step::Complete {
            file: "dates.rs",
            remove: None,
        },
        Step::Complete {
            file: "dates_test.rs",
            remove: None,
        },
    ]));
    let reviewer = std::sync::Arc::new(FakeAgent::new(vec![
        Step::Say("```agent-runner-review
{\"verdict\":\"changes_requested\",\"summary\":\"No tests\",\"findings\":[\"dates.rs has no test for invalid dates\"]}
```"),
        Step::Say("```agent-runner-review
{\"verdict\":\"approve\",\"summary\":\"Covered now\"}
```"),
    ]));
    let request = RunRequest {
        provider: "fake".into(),
        scope: RunScope::default(),
        budget: RunBudget::default(),
        workflow: "default".into(),
        mode: agent_runner_core::ExecutionMode::Task,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    let (implementer_factory, reviewer_factory) = (implementer.clone(), reviewer.clone());
    let factory = move |name: &str| -> Result<Box<dyn AgentExecutor>, String> {
        Ok(if name == "reviewer" {
            Box::new(Shared(reviewer_factory.clone()))
        } else {
            Box::new(Shared(implementer_factory.clone()))
        })
    };
    let mut notices = Vec::new();
    let mut notify = |notice: &Notice| notices.push(notice.clone());
    let finished = {
        let mut engine = Engine {
            store: &mut h.store,
            paths: &h.paths,
            executors: &factory,
            notify: &mut notify,
        };
        drive(&mut engine, &run.id, &DriveOptions::default()).expect("drive")
    };
    assert_eq!(finished.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(id).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.continuations, 1);
    let implementer_prompts = implementer.prompts.lock().expect("prompts").clone();
    assert!(implementer_prompts[1].contains("no test for invalid dates"));
    let review_prompts = reviewer.prompts.lock().expect("prompts").clone();
    assert_eq!(review_prompts.len(), 2);
    assert!(review_prompts[0].contains("Invalid dates are rejected"));
    assert!(review_prompts[1].contains("dates.rs") && review_prompts[1].contains("dates_test.rs"));
    let events = h
        .store
        .recent_events(Some(h.project.id), None, 50)
        .expect("events");
    assert!(events.iter().any(|e| e.kind == "review.approved"));
}

#[test]
fn native_runs_send_only_the_objective_and_still_verify() {
    let mut h = harness(vec![absent_gate("broken.flag")]);
    let mut task = NewTask::titled("Parse dates");
    task.acceptance_criteria = vec!["Invalid dates are rejected".into()];
    let id = h.store.create_task(h.project.id, &task).expect("task").id;
    let agent = FakeAgent::new(vec![Step::Complete {
        file: "dates.rs",
        remove: None,
    }]);
    let (run, notices, prompts) = run_mode(
        &mut h,
        agent,
        DriveOptions::default(),
        RunBudget::default(),
        RunScope::default(),
        ExecutionMode::Native,
    );
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    assert_eq!(run.mode, ExecutionMode::Native);
    let task = h.store.task(id).expect("task");
    assert_eq!(task.completion_source, Some(CompletionSource::Verified));
    assert!(prompts[0].starts_with("Parse dates\n"), "{}", prompts[0]);
    assert!(prompts[0].contains("Invalid dates are rejected"));
    assert!(!prompts[0].contains("## Rules") && !prompts[0].contains("broken.flag"));
}

#[test]
fn managed_runs_refuse_to_start_without_verification() {
    let mut h = harness(vec![]);
    add_task(&mut h, "Parse dates", Priority::High, None, 3);
    let (run, _, prompts) = run_mode(
        &mut h,
        FakeAgent::new(vec![]),
        DriveOptions::default(),
        RunBudget::default(),
        RunScope::default(),
        ExecutionMode::Managed,
    );
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(run.exit_reason, Some(ExitReason::PermissionRequired));
    assert!(prompts.is_empty());
}

#[test]
fn managed_runs_need_a_report_and_review_every_change() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    init_repository(&h.root);
    let id = add_task(&mut h, "Parse dates", Priority::High, None, 3);
    // No [review] is configured, so the run's own provider reviews; the third step is its verdict.
    let agent = FakeAgent::new(vec![
        Step::SilentWith { file: "dates.rs" },
        Step::Complete {
            file: "dates_test.rs",
            remove: None,
        },
        Step::Say(
            "```agent-runner-review\n{\"verdict\":\"approve\",\"summary\":\"Looks right\"}\n```",
        ),
    ]);
    let (run, notices, prompts) = run_mode(
        &mut h,
        agent,
        DriveOptions::default(),
        RunBudget::default(),
        RunScope::default(),
        ExecutionMode::Managed,
    );
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(id).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(
        task.continuations, 1,
        "an unreported session isn't accepted"
    );
    assert_eq!(prompts.len(), 3);
    assert!(prompts[1].contains("without reporting completion"));
    assert!(prompts[2].contains("agent-runner-review"));
    let events = h
        .store
        .recent_events(Some(h.project.id), None, 50)
        .expect("events");
    assert!(events.iter().any(|e| e.kind == "review.approved"));
}

#[test]
fn running_sessions_of_finished_runs_are_closed_by_recovery() {
    let mut h = harness(vec![]);
    let request = RunRequest {
        provider: "fake".into(),
        scope: RunScope::default(),
        budget: RunBudget::default(),
        workflow: "default".into(),
        mode: agent_runner_core::ExecutionMode::Task,
        allow_provider_fallback: false,
    };
    let run = create_run(&mut h.store, &h.project, &request).expect("run");
    let session = h
        .store
        .create_session(&NewSession {
            project_id: h.project.id,
            run_id: Some(run.id.clone()),
            task_id: None,
            provider: "fake".into(),
            model: None,
            origin: SessionOrigin::AgentRunner,
            objective: None,
            attempt: 1,
            log_path: None,
            native_session_id: None,
            start_tree: None,
        })
        .expect("session");
    h.store
        .finish_run(&run.id, RunStatus::Completed, ExitReason::ScopeComplete)
        .expect("finish");
    recover_stale_runs(&mut h.store).expect("recover");
    let status = h
        .store
        .list_sessions(Some(h.project.id), 10)
        .expect("sessions")
        .into_iter()
        .find(|s| s.id == session.id)
        .expect("session")
        .status;
    assert_eq!(status, SessionStatus::Interrupted);
}

#[test]
fn leftover_changes_in_a_slot_are_saved_before_it_is_reused() {
    let mut h = harness(vec![]);
    init_repository(&h.root);
    git(&h.root, &["branch", "agent-runner/integration"]);
    let first = add_task(&mut h, "First", Priority::High, None, 1);
    let second = add_task(&mut h, "Second", Priority::High, None, 1);
    let first = h.store.task(first).expect("task");
    let prepared =
        isolation::prepare_slot(&h.paths, &h.project, 1, &first, "feat/work").expect("prepare");
    assert!(prepared.rescued.is_none());
    std::fs::write(prepared.path.join("left.txt"), "unsaved").expect("write");
    let second = h.store.task(second).expect("task");
    let again = isolation::prepare_slot(&h.paths, &h.project, 1, &second, "feat/work")
        .expect("prepare again");
    let rescued = again.rescued.expect("leftover changes are saved");
    assert!(rescued.starts_with(isolation::RESCUE_REF_PREFIX));
    assert!(!again.path.join("left.txt").exists());
    let files = git_output(&h.root, &["ls-tree", "-r", "--name-only", &rescued]);
    assert!(files.lines().any(|line| line == "left.txt"), "{files}");
    assert!(
        git_output(&h.root, &["branch", "--list", "agent-runner/integration"])
            .contains("agent-runner/integration"),
        "legacy branches are left alone"
    );
}

#[test]
fn a_target_branch_checked_out_by_the_user_is_refused() {
    let mut h = harness(vec![]);
    init_repository(&h.root);
    let task = add_task(&mut h, "Anything", Priority::High, None, 1);
    let task = h.store.task(task).expect("task");
    let current = git_output(&h.root, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let error = isolation::prepare_slot(&h.paths, &h.project, 1, &task, &current)
        .err()
        .expect("refused");
    assert!(error.to_string().contains("checked out"), "{error}");
}

fn blocked_report(blocker: &str) -> String {
    format!(
        "Done.\n```agent-runner-result\n{{\"status\":\"blocked\",\"summary\":\"wrote it\",\"blocker\":\"{blocker}\"}}\n```"
    )
}

#[test]
fn sandbox_only_blockers_are_verified_outside_the_agent() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    let task = add_task(&mut h, "Provider tests", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![Step::Custom {
        file: "provider.rs",
        message: blocked_report(
            "cargo test failed with OS error 1312: the logon session can't use Credential Manager",
        ),
    }]);
    let (run, notices, _) = run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(run.status, RunStatus::Completed, "{notices:?}");
    let task = h.store.task(task).expect("task");
    assert_eq!(task.status, TaskStatus::Completed);
    assert_eq!(task.completion_source, Some(CompletionSource::Verified));
}

#[test]
fn blocked_tasks_keep_their_kind_and_repeated_shared_blockers_stop_the_run() {
    let mut h = harness(vec![absent_gate("never.flag")]);
    let first = add_task(&mut h, "First", Priority::High, None, 1);
    let second = add_task(&mut h, "Second", Priority::High, None, 1);
    let third = add_task(&mut h, "Third", Priority::High, None, 1);
    let agent = FakeAgent::new(vec![
        Step::Custom {
            file: "first.md",
            message: blocked_report("the GitHub CLI is unreachable from this session"),
        },
        Step::Custom {
            file: "second.md",
            message: blocked_report("no network access to reach the GitHub API"),
        },
        Step::Complete {
            file: "third.rs",
            remove: None,
        },
    ]);
    let (run, notices, prompts) =
        run_with(&mut h, agent, DriveOptions::default(), RunBudget::default());
    assert_eq!(
        run.exit_reason,
        Some(ExitReason::EnvironmentBlocked),
        "{notices:?}"
    );
    assert_eq!(
        prompts.len(),
        2,
        "no third session after the same blocker twice"
    );
    for id in [first, second] {
        let task = h.store.task(id).expect("task");
        assert_eq!(task.status, TaskStatus::Blocked);
        assert_eq!(
            task.blocker_kind,
            Some(agent_runner_core::BlockerKind::Network)
        );
    }
    assert_eq!(status(&h, third), TaskStatus::Pending);
    assert_eq!(
        run.consecutive_no_progress, 0,
        "blocked sessions that wrote files made progress"
    );
}

#[test]
fn agent_output_is_redacted_and_trimmed_before_it_is_stored() {
    let noisy = format!(
        "{}\nexport TOKEN=ghp_abcdefghijklmnopqrstuvwxyz0123\ntest result: FAILED",
        "compiling\n".repeat(1_000)
    );
    let (kind, message, payload) = session_event(&ProviderEvent::CommandExecuted {
        command: "cargo test".into(),
        exit_code: Some(101),
        output: Some(noisy),
    })
    .expect("commands are recorded");
    assert_eq!(kind, "agent.command");
    assert_eq!(message, "cargo test");
    assert_eq!(payload["exit_code"], 101);
    let output = payload["output"].as_str().expect("output");
    assert!(output.ends_with("test result: FAILED"), "the end is kept");
    assert!(output.chars().count() < 4_100);
    assert!(!output.contains("ghp_"), "{output}");

    let (kind, message, _) = session_event(&ProviderEvent::Message {
        text: "Using api_key=supersecretvalue to call the service".into(),
    })
    .expect("messages are recorded");
    assert_eq!(kind, "agent.message");
    assert!(!message.contains("supersecretvalue"), "{message}");

    assert!(
        session_event(&ProviderEvent::RateLimit {
            status: "allowed".into(),
            limit_type: None,
            resets_at: None,
            utilization: None,
        })
        .is_none()
    );
}
