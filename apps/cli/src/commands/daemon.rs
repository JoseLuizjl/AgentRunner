use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use agent_runner_config::AppPaths;
use agent_runner_core::RunStatus;
use agent_runner_engine::{registry, run};
use agent_runner_process::{ProcessSpec, find_executable, process_is_alive, spawn_detached};
use agent_runner_store::NewEvent;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::app::App;
use crate::cli::DaemonCommand;
use crate::commands::run::short;
use crate::error::{CliError, CliResult};

const TICK: Duration = Duration::from_secs(5);
const SERVICE_NAME: &str = "agent-runner";
const WINDOWS_TASK: &str = "Agent Runner Daemon";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonState {
    pub pid: u32,
    pub version: String,
    pub started_at: DateTime<Utc>,
    pub heartbeat_at: DateTime<Utc>,
    pub active_workers: usize,
}

fn state_path(paths: &AppPaths) -> PathBuf {
    paths.run_dir().join("daemon.json")
}

fn stop_path(paths: &AppPaths) -> PathBuf {
    paths.run_dir().join("daemon.stop")
}

pub fn read_state(paths: &AppPaths) -> Option<DaemonState> {
    let text = std::fs::read_to_string(state_path(paths)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn running_daemon(paths: &AppPaths) -> Option<DaemonState> {
    read_state(paths).filter(|state| {
        state.pid != std::process::id()
            && process_is_alive(state.pid)
            && Utc::now() - state.heartbeat_at < chrono::Duration::seconds(60)
    })
}

fn write_state(paths: &AppPaths, state: &DaemonState) -> CliResult {
    std::fs::create_dir_all(paths.run_dir())?;
    let path = state_path(paths);
    let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
    std::fs::write(
        &temporary,
        serde_json::to_string_pretty(state).unwrap_or_default(),
    )?;
    std::fs::rename(&temporary, &path)?;
    Ok(())
}

fn log_line(message: &str) {
    eprintln!("{} {message}", Utc::now().format("%Y-%m-%dT%H:%M:%SZ"));
}

struct DaemonLock {
    path: PathBuf,
}

impl DaemonLock {
    fn acquire(paths: &AppPaths) -> CliResult<DaemonLock> {
        std::fs::create_dir_all(paths.run_dir())?;
        let path = paths.daemon_lock();
        for _ in 0..2 {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(mut file) => {
                    use std::io::Write;
                    write!(file, "{}", std::process::id())?;
                    return Ok(DaemonLock { path });
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let owner = std::fs::read_to_string(&path)
                        .ok()
                        .and_then(|text| text.trim().parse::<u32>().ok());
                    if let Some(pid) = owner.filter(|pid| process_is_alive(*pid)) {
                        return Err(CliError::invalid(format!(
                            "the daemon is already running (pid {pid})"
                        )));
                    }
                    std::fs::remove_file(&path)?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(CliError::invalid(
            "another daemon is starting at the same time",
        ))
    }
}

impl Drop for DaemonLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn serve(app: &mut App, once: bool) -> CliResult {
    let _lock = DaemonLock::acquire(&app.paths)?;
    let _ = std::fs::remove_file(stop_path(&app.paths));
    let program = std::env::current_exe()?;
    let started_at = Utc::now();
    let mut workers: HashMap<String, std::process::Child> = HashMap::new();
    let mut last_reindex = Instant::now() - Duration::from_secs(3600);
    let reindex_every = Duration::from_secs(600);
    log_line(&format!("daemon started (pid {})", std::process::id()));
    loop {
        workers.retain(|_, child| matches!(child.try_wait(), Ok(None)));
        write_state(
            &app.paths,
            &DaemonState {
                pid: std::process::id(),
                version: env!("CARGO_PKG_VERSION").to_string(),
                started_at,
                heartbeat_at: Utc::now(),
                active_workers: workers.len(),
            },
        )?;
        let store = app.store()?;
        for stale in run::recover_stale_runs(store)? {
            log_line(&format!(
                "run {} was interrupted; leases released",
                short(&stale.id)
            ));
        }
        let max_auto_resumes = app
            .config
            .runs
            .auto_resume_after_restart
            .then_some(app.config.runs.max_auto_resumes);
        let due = app.store()?.due_runs(Utc::now(), max_auto_resumes)?;
        for run in due {
            if workers.contains_key(&run.id) {
                continue;
            }
            if run.status == RunStatus::Interrupted {
                let limit = app.config.runs.max_auto_resumes;
                let store = app.store()?;
                store.set_run_auto_resumes(&run.id, run.auto_resumes + 1)?;
                store.add_event(&NewEvent {
                    project_id: Some(run.project_id),
                    run_id: Some(run.id.clone()),
                    kind: "run.auto_resumed".into(),
                    message: format!(
                        "resuming after an interruption ({}/{})",
                        run.auto_resumes + 1,
                        limit
                    ),
                    ..NewEvent::default()
                })?;
            }
            let log = app
                .paths
                .logs_dir()
                .join(format!("run-{}.log", short(&run.id)));
            match spawn_detached(
                &program,
                &["run".into(), "execute".into(), run.id.clone()],
                &log,
            ) {
                Ok(child) => {
                    log_line(&format!(
                        "resuming run {} ({}) in worker {}",
                        short(&run.id),
                        run.status,
                        child.id()
                    ));
                    workers.insert(run.id.clone(), child);
                }
                Err(error) => log_line(&format!(
                    "could not start worker for run {}: {error}",
                    short(&run.id)
                )),
            }
        }
        if last_reindex.elapsed() >= reindex_every {
            let projects = app.store()?.list_projects()?;
            let indexable = projects.iter().filter(|p| {
                p.state != agent_runner_core::ProjectState::Archived
                    && Path::new(&p.root_path).is_dir()
            });
            for project in indexable {
                match registry::index_documents(app.store()?, project, 0) {
                    Ok(report) if report.documents_indexed + report.documents_removed > 0 => {
                        log_line(&format!(
                            "reindexed {}: {} changed, {} removed",
                            project.slug, report.documents_indexed, report.documents_removed
                        ))
                    }
                    Ok(_) => {}
                    Err(error) => log_line(&format!("reindex of {} failed: {error}", project.slug)),
                }
            }
            registry::reconcile_missing(app.store()?)?;
            last_reindex = Instant::now();
        }
        if once {
            break;
        }
        let deadline = Instant::now() + TICK;
        while Instant::now() < deadline {
            if stop_path(&app.paths).exists() {
                let _ = std::fs::remove_file(stop_path(&app.paths));
                let _ = std::fs::remove_file(state_path(&app.paths));
                log_line(
                    "daemon stopped on request; running workers continue until their runs finish or are stopped",
                );
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    let _ = std::fs::remove_file(state_path(&app.paths));
    let started: Vec<String> = workers.keys().cloned().collect();
    app.out.emit(&json!({ "workers_started": started }), |_| {
        format!(
            "Maintenance pass complete; started {} worker(s).",
            started.len()
        )
    });
    Ok(())
}

pub fn ensure_running(app: &App) -> CliResult<Option<u32>> {
    if running_daemon(&app.paths).is_some() {
        return Ok(None);
    }
    let program = std::env::current_exe()?;
    let log = app.paths.logs_dir().join("daemon.log");
    let pid = spawn_detached(&program, &["daemon".into(), "run".into()], &log)?.id();
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if running_daemon(&app.paths).is_some() {
            return Ok(Some(pid));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err(CliError::failure(format!(
        "the daemon did not report readiness; see {}",
        log.display()
    )))
}

#[derive(Debug, Serialize)]
struct AutostartPlan {
    mechanism: &'static str,
    commands: Vec<Vec<String>>,
    files: Vec<(PathBuf, String)>,
    removals: Vec<PathBuf>,
}

fn systemd_unit(program: &Path) -> String {
    format!(
        "[Unit]
Description=Agent Runner daemon
After=default.target

[Service]
Type=simple
ExecStart={} daemon run
Restart=on-failure
RestartSec=10

[Install]
WantedBy=default.target
",
        program.display()
    )
}

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| item.to_string()).collect()
}

fn autostart_plan(install: bool) -> CliResult<AutostartPlan> {
    let program = std::env::current_exe()?;
    if cfg!(windows) {
        let task_command = format!("\"{}\" daemon run", program.display());
        let commands = if install {
            vec![args(&[
                "schtasks",
                "/Create",
                "/F",
                "/SC",
                "ONLOGON",
                "/RL",
                "LIMITED",
                "/TN",
                WINDOWS_TASK,
                "/TR",
                &task_command,
            ])]
        } else {
            vec![args(&["schtasks", "/Delete", "/F", "/TN", WINDOWS_TASK])]
        };
        return Ok(AutostartPlan {
            mechanism: "Windows Task Scheduler (at logon, current user, limited rights)",
            commands,
            files: Vec::new(),
            removals: Vec::new(),
        });
    }
    if cfg!(target_os = "linux") {
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .ok_or_else(|| {
                CliError::failure("cannot determine the user configuration directory")
            })?;
        let unit = config_home
            .join("systemd")
            .join("user")
            .join(format!("{SERVICE_NAME}.service"));
        let service = format!("{SERVICE_NAME}.service");
        return Ok(if install {
            AutostartPlan {
                mechanism: "systemd user service",
                commands: vec![
                    args(&["systemctl", "--user", "daemon-reload"]),
                    args(&["systemctl", "--user", "enable", "--now", &service]),
                ],
                files: vec![(unit, systemd_unit(&program))],
                removals: Vec::new(),
            }
        } else {
            AutostartPlan {
                mechanism: "systemd user service",
                commands: vec![
                    args(&["systemctl", "--user", "disable", "--now", &service]),
                    args(&["systemctl", "--user", "daemon-reload"]),
                ],
                files: Vec::new(),
                removals: vec![unit],
            }
        });
    }
    Err(CliError::unavailable(
        "automatic startup is only implemented for Windows and Linux; run `agent-runner daemon start` manually",
    ))
}

fn run_plan_command(command: &[String]) -> CliResult {
    let (program, rest) = command
        .split_first()
        .ok_or_else(|| CliError::failure("empty command"))?;
    let resolved = find_executable(program)
        .ok_or_else(|| CliError::unavailable(format!("{program} is not available")))?;
    let output = agent_runner_process::run(
        &ProcessSpec::new(resolved)
            .args(rest.iter().cloned())
            .timeout(Duration::from_secs(60)),
    )?;
    if !output.success() {
        return Err(CliError::failure(format!(
            "`{}` failed: {}",
            command.join(" "),
            output.combined().trim()
        )));
    }
    Ok(())
}

pub fn run_command(app: &mut App, command: DaemonCommand) -> CliResult {
    match command {
        DaemonCommand::Run { once } => serve(app, once),
        DaemonCommand::Start => {
            let started = ensure_running(app)?;
            let state = read_state(&app.paths);
            app.out.emit(
                &json!({ "started": started.is_some(), "state": state }),
                |style| match started {
                    Some(pid) => format!("{} daemon (pid {pid})", style.green("Started")),
                    None => format!(
                        "The daemon is already running (pid {})",
                        state.map(|s| s.pid).unwrap_or_default()
                    ),
                },
            );
            Ok(())
        }
        DaemonCommand::Stop => {
            let Some(state) = running_daemon(&app.paths) else {
                app.out.emit(&json!({ "running": false }), |_| {
                    "The daemon is not running.".into()
                });
                return Ok(());
            };
            std::fs::create_dir_all(app.paths.run_dir())?;
            std::fs::write(stop_path(&app.paths), "stop")?;
            let deadline = Instant::now() + Duration::from_secs(15);
            while Instant::now() < deadline && process_is_alive(state.pid) {
                std::thread::sleep(Duration::from_millis(200));
            }
            if process_is_alive(state.pid) {
                return Err(CliError::failure(format!(
                    "the daemon (pid {}) did not stop within 15 seconds",
                    state.pid
                )));
            }
            app.out.emit(&json!({ "stopped": state.pid }), |style| {
                format!("{} daemon (pid {})", style.green("Stopped"), state.pid)
            });
            Ok(())
        }
        DaemonCommand::Status => {
            let state = running_daemon(&app.paths);
            let waiting = app.store()?.list_runs(
                None,
                &[
                    agent_runner_core::RunStatus::Waiting,
                    agent_runner_core::RunStatus::Queued,
                ],
                50,
            )?;
            app.out.emit(&json!({ "running": state.is_some(), "state": state, "pending_runs": waiting.len() }), |style| match &state {
                Some(state) => format!(
                    "{} pid {} · version {} · up since {} · {} active worker(s) · {} run(s) waiting or queued",
                    style.green("running"),
                    state.pid,
                    state.version,
                    state.started_at.format("%Y-%m-%d %H:%M UTC"),
                    state.active_workers,
                    waiting.len()
                ),
                None => format!(
                    "{} · {} run(s) waiting or queued{}",
                    style.dim("not running"),
                    waiting.len(),
                    if waiting.is_empty() { String::new() } else { "; start it with `agent-runner daemon start`".into() }
                ),
            });
            Ok(())
        }
        DaemonCommand::Install { yes } | DaemonCommand::Uninstall { yes } if !yes => {
            let install = matches!(command, DaemonCommand::Install { .. });
            let plan = autostart_plan(install)?;
            app.out.emit(&json!({ "dry_run": true, "plan": plan }), |style| {
                let mut lines = vec![format!("{} via {}", if install { "Install automatic startup" } else { "Remove automatic startup" }, plan.mechanism)];
                for (path, _) in &plan.files {
                    lines.push(format!("  write {}", path.display()));
                }
                for path in &plan.removals {
                    lines.push(format!("  delete {}", path.display()));
                }
                for command in &plan.commands {
                    lines.push(format!("  run   {}", command.join(" ")));
                }
                lines.push(style.dim("Re-run with --yes to apply. Starting at login resumes waiting runs; it never starts new work on its own."));
                lines.join("\n")
            });
            Ok(())
        }
        DaemonCommand::Install { .. } | DaemonCommand::Uninstall { .. } => {
            let install = matches!(command, DaemonCommand::Install { .. });
            let plan = autostart_plan(install)?;
            for (path, contents) in &plan.files {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, contents)?;
            }
            for command in &plan.commands {
                if let Err(error) = run_plan_command(command) {
                    if install {
                        return Err(error);
                    }
                    app.out.progress(&error.message);
                }
            }
            for path in &plan.removals {
                if path.exists() {
                    std::fs::remove_file(path)?;
                }
            }
            app.out
                .emit(&json!({ "applied": true, "plan": plan }), |style| {
                    format!(
                        "{} {}",
                        style.green(if install { "Installed" } else { "Removed" }),
                        plan.mechanism
                    )
                });
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_process_holds_the_daemon_lock() {
        let dir = tempfile::tempdir().expect("tempdir");
        let paths = AppPaths::rooted(dir.path());
        let first = DaemonLock::acquire(&paths).expect("first lock");
        assert!(DaemonLock::acquire(&paths).is_err());
        drop(first);
        assert!(!paths.daemon_lock().exists());
        std::fs::write(paths.daemon_lock(), "4294967000").expect("stale lock");
        let recovered = DaemonLock::acquire(&paths).expect("stale lock is replaced");
        drop(recovered);
        assert!(!paths.daemon_lock().exists());
    }

    #[test]
    fn systemd_unit_runs_the_daemon() {
        let unit = systemd_unit(Path::new("/usr/local/bin/agent-runner"));
        assert!(unit.contains("ExecStart=/usr/local/bin/agent-runner daemon run"));
        assert!(unit.contains("WantedBy=default.target"));
    }
}
