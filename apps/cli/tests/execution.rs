mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{Sandbox, path_str};

fn fake_agent(sandbox: &Sandbox) -> PathBuf {
    if cfg!(windows) {
        sandbox.write(
            "agent/fake-agent.cmd",
            "@echo off\r\necho created> output.txt\r\necho Work finished.\r\necho ```agent-runner-result\r\necho {\"status\":\"completed\",\"summary\":\"created output.txt\"}\r\necho ```\r\n",
        )
    } else {
        let path = sandbox.write(
            "agent/fake-agent.sh",
            "#!/bin/sh\necho created > output.txt\necho 'Work finished.'\necho '```agent-runner-result'\necho '{\"status\":\"completed\",\"summary\":\"created output.txt\"}'\necho '```'\n",
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        path
    }
}

fn configure(sandbox: &Sandbox) -> PathBuf {
    let agent = fake_agent(sandbox);
    let config = sandbox.home.path().join("config").join("config.toml");
    std::fs::create_dir_all(config.parent().expect("parent")).expect("mkdir");
    std::fs::write(
        &config,
        format!(
            "default_provider = \"fake\"\n\n[providers.fake]\nkind = \"command\"\ncommand = '{}'\n",
            path_str(&agent)
        ),
    )
    .expect("config");
    let root = sandbox.mkdir("project");
    sandbox.write(
        "project/.agent-runner/project.toml",
        "[[verify]]\nname = \"smoke\"\nrun = \"echo verified\"\n",
    );
    root
}

fn json_in(sandbox: &Sandbox, root: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let output = sandbox
        .cmd()
        .current_dir(root)
        .arg("--json")
        .args(args)
        .output()
        .expect("run");
    assert!(
        output.status.success(),
        "{args:?}: {}\n{}",
        String::from_utf8_lossy(&output.stderr),
        String::from_utf8_lossy(&output.stdout)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

#[test]
fn start_runs_tasks_through_a_command_provider_and_verifies_them() {
    let sandbox = Sandbox::new();
    let root = configure(&sandbox);
    json_in(&sandbox, &root, &["init"]);
    json_in(&sandbox, &root, &["project", "trust", "--yes"]);
    let first = json_in(&sandbox, &root, &["task", "add", "Create output"]);
    json_in(
        &sandbox,
        &root,
        &[
            "task",
            "add",
            "Follow up",
            "--depends-on",
            first["key"].as_str().expect("key"),
        ],
    );
    let finished = json_in(&sandbox, &root, &["start"]);
    assert_eq!(finished["run"]["status"], "completed", "{finished}");
    assert_eq!(finished["run"]["exit_reason"], "scope_complete");
    assert_eq!(finished["run"]["tasks_completed"], 2);
    assert_eq!(finished["run"]["mode"], "task");
    assert!(root.join("output.txt").exists());
    let tasks = json_in(&sandbox, &root, &["task", "list", "--all"]);
    for entry in tasks.as_array().expect("tasks") {
        assert_eq!(entry["task"]["completion_source"], "verified");
    }
    let sessions = json_in(&sandbox, &root, &["session", "list"]);
    assert_eq!(sessions.as_array().expect("sessions").len(), 2);
    let session_id = sessions[0]["id"].as_str().expect("id").to_string();
    let log = sandbox
        .cmd()
        .current_dir(&root)
        .args(["session", "log", &session_id])
        .output()
        .expect("log");
    assert!(String::from_utf8_lossy(&log.stdout).contains("Work finished"));
    let status = json_in(&sandbox, &root, &["status"]);
    assert_eq!(status[0]["tasks"]["completed"], 2);
}

#[test]
fn scenario_i_fix_command_handles_a_small_request_without_planning_overhead() {
    let sandbox = Sandbox::new();
    let root = configure(&sandbox);
    json_in(&sandbox, &root, &["init"]);
    json_in(&sandbox, &root, &["project", "trust", "--yes"]);
    let finished = json_in(
        &sandbox,
        &root,
        &["fix", "Startup crashes when config is missing"],
    );
    assert_eq!(finished["run"]["status"], "completed");
    assert_eq!(finished["run"]["workflow"], "fix");
    assert_eq!(
        finished["run"]["mode"], "native",
        "single requests default to native"
    );
    let tasks = json_in(&sandbox, &root, &["task", "list", "--all"]);
    let tasks = tasks.as_array().expect("tasks");
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["task"]["kind"], "bug");
    assert_eq!(
        json_in(&sandbox, &root, &["milestone", "list"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json_in(&sandbox, &root, &["feature", "list"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );
}

#[test]
fn detached_runs_finish_in_the_background() {
    let sandbox = Sandbox::new();
    let root = configure(&sandbox);
    json_in(&sandbox, &root, &["init"]);
    json_in(&sandbox, &root, &["project", "trust", "--yes"]);
    json_in(&sandbox, &root, &["task", "add", "Background work"]);
    let started = json_in(&sandbox, &root, &["start", "--detach"]);
    let run_id = started["run"]["id"].as_str().expect("id").to_string();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let runs = json_in(&sandbox, &root, &["run", "list"]);
        let status = runs[0]["status"].as_str().unwrap_or_default().to_string();
        if status == "completed" {
            assert_eq!(runs[0]["id"], run_id.as_str());
            break;
        }
        assert!(
            Instant::now() < deadline,
            "detached run did not finish: {status}"
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[test]
fn start_refuses_when_nothing_is_actionable() {
    let sandbox = Sandbox::new();
    let root = configure(&sandbox);
    json_in(&sandbox, &root, &["init"]);
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["start"])
        .assert()
        .code(3);
}

#[test]
fn provider_list_reports_configured_command_provider() {
    let sandbox = Sandbox::new();
    configure(&sandbox);
    let providers = sandbox.json(&["provider", "list"]);
    let list = providers["providers"].as_array().expect("providers");
    let fake = list
        .iter()
        .find(|p| p["id"] == "fake")
        .expect("fake provider");
    assert_eq!(fake["installed"], true);
    assert_eq!(fake["support"], "custom");
    assert!(list.iter().any(|p| p["id"] == "claude"));
}

#[test]
fn daemon_executes_queued_runs() {
    let sandbox = Sandbox::new();
    let root = configure(&sandbox);
    json_in(&sandbox, &root, &["init"]);
    json_in(&sandbox, &root, &["project", "trust", "--yes"]);
    json_in(&sandbox, &root, &["task", "add", "Queued work"]);
    let queued = json_in(&sandbox, &root, &["start", "--queue"]);
    assert_eq!(queued["run"]["status"], "queued");
    json_in(&sandbox, &root, &["daemon", "run", "--once"]);
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let runs = json_in(&sandbox, &root, &["run", "list"]);
        if runs[0]["status"] == "completed" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "queued run was not executed: {}",
            runs[0]["status"]
        );
        std::thread::sleep(Duration::from_millis(300));
    }
}

#[test]
fn daemon_start_status_and_stop() {
    let sandbox = Sandbox::new();
    let started = sandbox.json(&["daemon", "start"]);
    assert_eq!(started["started"], true);
    let status = sandbox.json(&["daemon", "status"]);
    assert_eq!(status["running"], true);
    let again = sandbox.json(&["daemon", "start"]);
    assert_eq!(again["started"], false);
    sandbox.json(&["daemon", "stop"]);
    let status = sandbox.json(&["daemon", "status"]);
    assert_eq!(status["running"], false);
}

#[test]
fn daemon_install_previews_without_applying() {
    let sandbox = Sandbox::new();
    let output = sandbox
        .cmd()
        .args(["--json", "daemon", "install"])
        .output()
        .expect("run");
    if cfg!(any(windows, target_os = "linux")) {
        assert!(output.status.success());
        let plan: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
        assert_eq!(plan["dry_run"], true);
    }
}
