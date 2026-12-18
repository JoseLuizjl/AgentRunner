use std::path::Path;
use std::time::Duration;

use agent_runner_config::{AppPaths, ProjectConfig, VerificationCommand};
use agent_runner_core::Project;
use agent_runner_core::text::{excerpt, redact_secrets};
use agent_runner_git::Git;
use agent_runner_process::{CancelFlag, ProcessSpec, Termination, run_streaming};
use agent_runner_store::{NewVerification, Store};
use serde::Serialize;

use crate::{EngineError, EngineResult};

const OUTPUT_EXCERPT_CHARS: usize = 4_000;

#[derive(Debug, Clone, Serialize)]
pub struct GateResult {
    pub name: String,
    pub command: String,
    pub required: bool,
    pub passed: bool,
    pub exit_code: Option<i32>,
    pub timed_out: bool,
    pub duration_ms: u64,
    pub output_excerpt: String,
    pub verification_id: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VerificationReport {
    pub passed: bool,
    pub gates: Vec<GateResult>,
    pub revision: Option<String>,
    pub note: Option<String>,
}

impl VerificationReport {
    pub fn failures(&self) -> Vec<&GateResult> {
        self.gates
            .iter()
            .filter(|gate| gate.required && !gate.passed)
            .collect()
    }

    pub fn summary(&self) -> String {
        if self.gates.is_empty() {
            return self
                .note
                .clone()
                .unwrap_or_else(|| "no verification gates configured".into());
        }
        self.gates
            .iter()
            .map(|gate| {
                let state = if gate.passed {
                    "passed"
                } else if gate.timed_out {
                    "timed out"
                } else {
                    "failed"
                };
                format!("{} {state}", gate.name)
            })
            .collect::<Vec<_>>()
            .join(", ")
    }
}

pub struct VerificationContext<'a> {
    pub task_id: Option<i64>,
    pub run_id: Option<&'a str>,
    pub session_id: Option<&'a str>,
    pub workdir: Option<&'a Path>,
}

pub fn trusted_commands(
    store: &Store,
    paths: &AppPaths,
    project: &Project,
) -> EngineResult<Vec<VerificationCommand>> {
    let root = Path::new(&project.root_path);
    let loaded = ProjectConfig::load_for(paths, &project.slug, root)?;
    if loaded.config.verify.is_empty() {
        return Ok(Vec::new());
    }
    let approved = store.trusted_config_hash(project.id)?;
    if !loaded.trusted(approved.as_deref()) {
        return Err(EngineError::PermissionRequired(format!(
            "{} has verification commands that have not been approved since it last changed; review it and run `agent-runner project trust`",
            loaded.path.display()
        )));
    }
    Ok(loaded.config.verify)
}

fn environment_label() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

fn evidence_revision(root: &Path) -> Option<String> {
    let git = Git::try_open(root)?;
    let head = git.head().unwrap_or_else(|| "unborn".into());
    let tree = git
        .working_tree_id()
        .unwrap_or_else(|_| "unavailable".into());
    Some(format!("{head} tree={tree}"))
}

pub fn run_gates(
    store: &mut Store,
    project: &Project,
    commands: &[VerificationCommand],
    context: &VerificationContext<'_>,
    cancel: &CancelFlag,
    mut on_gate: impl FnMut(&GateResult),
) -> EngineResult<VerificationReport> {
    let root = context
        .workdir
        .unwrap_or_else(|| Path::new(&project.root_path));
    let revision = Git::try_open(root).and_then(|git| git.head());
    if commands.is_empty() {
        return Ok(VerificationReport {
            passed: true,
            gates: Vec::new(),
            revision,
            note: Some("no verification gates configured; completion relies on the agent report and observed changes".into()),
        });
    }
    let mut gates = Vec::with_capacity(commands.len());
    for command in commands {
        if cancel.is_cancelled() {
            break;
        }
        let checked_revision = evidence_revision(root);
        let spec = ProcessSpec::shell(&command.run)
            .cwd(root)
            .env("AGENT_RUNNER_VERIFY", "1")
            .env("CI", "1")
            .timeout(Duration::from_secs(
                u64::from(command.timeout_minutes.max(1)) * 60,
            ));
        let output = run_streaming(&spec, None, cancel, || {})?;
        let timed_out = output.termination == Termination::TimedOut;
        let passed = output.success();
        let text = redact_secrets(&excerpt(&output.combined(), OUTPUT_EXCERPT_CHARS));
        let record = store.add_verification(&NewVerification {
            project_id: project.id,
            task_id: context.task_id,
            run_id: context.run_id.map(str::to_string),
            session_id: context.session_id.map(str::to_string),
            gate: command.name.clone(),
            command: command.run.clone(),
            exit_code: output.exit_code(),
            passed,
            output_excerpt: text.clone(),
            duration_ms: output.duration.as_millis() as u64,
            revision: checked_revision,
            environment: environment_label(),
        })?;
        let gate = GateResult {
            name: command.name.clone(),
            command: command.run.clone(),
            required: command.required,
            passed,
            exit_code: output.exit_code(),
            timed_out,
            duration_ms: record.duration_ms,
            output_excerpt: text,
            verification_id: record.id,
        };
        on_gate(&gate);
        gates.push(gate);
    }
    let complete = gates.len() == commands.len();
    let passed = complete && gates.iter().all(|gate| gate.passed || !gate.required);
    Ok(VerificationReport {
        passed,
        gates,
        revision,
        note: (!complete).then(|| "verification was cancelled before all gates ran".to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use agent_runner_store::NewProject;

    fn project_in(dir: &Path) -> (Store, Project) {
        let mut store = Store::open_in_memory().expect("store");
        let project = store
            .insert_project(&NewProject {
                name: "Verify".into(),
                root_path: dir.to_string_lossy().to_string(),
                ..NewProject::default()
            })
            .expect("project");
        (store, project)
    }

    fn gate(name: &str, run: &str, required: bool) -> VerificationCommand {
        VerificationCommand {
            name: name.into(),
            run: run.into(),
            timeout_minutes: 1,
            required,
        }
    }

    #[test]
    fn evidence_tracks_uncommitted_edits() {
        let dir = tempfile::tempdir().expect("tempdir");
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(dir.path())
                .status()
                .expect("test fixture")
                .success()
        );
        let file = dir.path().join("code");
        std::fs::write(&file, "one").expect("test fixture");
        let before = evidence_revision(dir.path()).expect("test fixture");
        std::fs::write(file, "two").expect("test fixture");
        assert_ne!(before, evidence_revision(dir.path()).expect("test fixture"));
    }

    #[test]
    fn untrusted_configuration_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let config = ProjectConfig {
            verify: vec![gate("test", "exit 0", true)],
            ..ProjectConfig::default()
        };
        let hash = config
            .save_to(&ProjectConfig::repository_path(dir.path()))
            .expect("save");
        let (mut store, project) = project_in(dir.path());
        let paths = AppPaths::rooted(&dir.path().join("home"));
        assert!(matches!(
            trusted_commands(&store, &paths, &project),
            Err(EngineError::PermissionRequired(_))
        ));
        store
            .set_trusted_config_hash(project.id, Some(&hash))
            .expect("trust");
        assert_eq!(
            trusted_commands(&store, &paths, &project)
                .expect("trusted")
                .len(),
            1
        );
        std::fs::write(
            ProjectConfig::repository_path(dir.path()),
            "verify = [{ name = \"x\", run = \"evil\" }]\n",
        )
        .expect("tamper");
        assert!(matches!(
            trusted_commands(&store, &paths, &project),
            Err(EngineError::PermissionRequired(_))
        ));
    }

    #[test]
    fn records_evidence_and_honours_optional_gates() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (mut store, project) = project_in(dir.path());
        let commands = vec![gate("ok", "echo fine", true), gate("lint", "exit 1", false)];
        let report = run_gates(
            &mut store,
            &project,
            &commands,
            &VerificationContext {
                task_id: None,
                run_id: None,
                session_id: None,
                workdir: None,
            },
            &CancelFlag::new(),
            |_| {},
        )
        .expect("run");
        assert!(report.passed);
        assert_eq!(report.gates.len(), 2);
        assert!(!report.gates[1].passed);
        assert_eq!(
            store
                .verifications(project.id, None, 10)
                .expect("records")
                .len(),
            2
        );
        let failing = vec![gate("test", "exit 3", true)];
        let report = run_gates(
            &mut store,
            &project,
            &failing,
            &VerificationContext {
                task_id: None,
                run_id: None,
                session_id: None,
                workdir: None,
            },
            &CancelFlag::new(),
            |_| {},
        )
        .expect("run");
        assert!(!report.passed);
        assert_eq!(report.failures()[0].exit_code, Some(3));
    }
}
