mod common;

use common::{Sandbox, path_str};
use predicates::prelude::*;

fn project(sandbox: &Sandbox) -> std::path::PathBuf {
    let root = sandbox.mkdir("app");
    sandbox.write(
        "app/README.md",
        "# App\n\nA small application used in tests.",
    );
    sandbox.write(
        "app/.agent-runner/project.toml",
        "[[verify]]\nname = \"check\"\nrun = \"echo verified\"\n",
    );
    root
}

fn in_project(sandbox: &Sandbox, root: &std::path::Path, args: &[&str]) -> serde_json::Value {
    let output = sandbox
        .cmd()
        .current_dir(root)
        .arg("--json")
        .args(args)
        .output()
        .expect("run");
    assert!(
        output.status.success(),
        "{args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

#[test]
fn scenario_a_manage_project_without_any_ai_provider() {
    let sandbox = Sandbox::new();
    let root = project(&sandbox);
    let init = in_project(&sandbox, &root, &["init"]);
    assert_eq!(init["config_created"], false);
    assert_eq!(init["trusted"], false);

    let schema = in_project(
        &sandbox,
        &root,
        &[
            "task",
            "add",
            "Design schema",
            "--priority",
            "high",
            "-a",
            "Tables documented",
        ],
    );
    let schema_key = schema["key"].as_str().expect("key").to_string();
    let api = in_project(
        &sandbox,
        &root,
        &["task", "add", "Build API", "--depends-on", &schema_key],
    );
    let api_key = api["key"].as_str().expect("key").to_string();

    let next = in_project(&sandbox, &root, &["task", "next"]);
    assert_eq!(next["task"]["key"], schema_key.as_str());

    sandbox
        .cmd()
        .current_dir(&root)
        .args(["task", "dep", "add", &schema_key, &api_key])
        .assert()
        .code(4)
        .stderr(predicate::str::contains("cycle"));

    sandbox
        .cmd()
        .current_dir(&root)
        .args(["task", "done", &schema_key, "--verify"])
        .assert()
        .code(6)
        .stderr(predicate::str::contains("project trust"));
    let preview = in_project(&sandbox, &root, &["project", "trust"]);
    assert_eq!(preview["trusted"], false);
    assert_eq!(preview["preview"], true);
    assert!(!preview["verify"].as_array().expect("commands").is_empty());
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["task", "done", &schema_key, "--verify"])
        .assert()
        .code(6);
    in_project(&sandbox, &root, &["project", "trust", "--yes"]);
    let done = in_project(&sandbox, &root, &["task", "done", &schema_key, "--verify"]);
    assert_eq!(done["task"]["completion_source"], "verified");
    assert_eq!(done["verification"]["passed"], true);

    let next = in_project(&sandbox, &root, &["task", "next"]);
    assert_eq!(next["task"]["key"], api_key.as_str());

    let shown = in_project(&sandbox, &root, &["task", "show", &schema_key]);
    assert_eq!(
        shown["verifications"]
            .as_array()
            .expect("verifications")
            .len(),
        1
    );

    let feature = in_project(&sandbox, &root, &["feature", "add", "Accounts"]);
    let feature_key = feature["key"].as_str().expect("key").to_string();
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["feature", "set", &feature_key, "verified", "-e", "trust me"])
        .assert()
        .code(4);
    let verification_id = shown["verifications"][0]["id"]
        .as_i64()
        .expect("id")
        .to_string();
    let verified = in_project(
        &sandbox,
        &root,
        &[
            "feature",
            "set",
            &feature_key,
            "verified",
            "-e",
            "gate passed",
            "--kind",
            "verification",
            "--verification",
            &verification_id,
        ],
    );
    assert_eq!(verified["maturity"], "verified");

    let export_dir = sandbox.path("export");
    let exported = in_project(
        &sandbox,
        &root,
        &["export", "--dir", &path_str(&export_dir)],
    );
    assert_eq!(exported["files"].as_array().expect("files").len(), 6);
    let roadmap = std::fs::read_to_string(export_dir.join("ROADMAP.md")).expect("roadmap");
    assert!(roadmap.contains(&format!("[x] {schema_key} Design schema")));
    let tasks: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(export_dir.join("TASKS.json")).expect("tasks"),
    )
    .expect("json");
    assert_eq!(tasks["tasks"][1]["dependencies"][0], schema_key.as_str());
}

#[test]
fn init_writes_trusted_configuration_with_detected_commands() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("rusty");
    sandbox.write("rusty/Cargo.toml", "[package]\nname = \"rusty\"\n");
    let init = in_project(&sandbox, &root, &["init", "--level", "structured"]);
    assert_eq!(init["config_created"], true);
    assert_eq!(init["trusted"], true);
    assert_eq!(init["project"]["org_level"], "structured");
    let runs: Vec<&str> = init["verify"]
        .as_array()
        .expect("verify")
        .iter()
        .filter_map(|v| v["run"].as_str())
        .collect();
    assert!(runs.contains(&"cargo test --workspace"));
    assert!(
        !root.join(".agent-runner").exists(),
        "init adds nothing to the repository"
    );
    let config = in_project(&sandbox, &root, &["project", "config"]);
    assert_eq!(config["source"], "external");
    assert!(
        config["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("rusty.toml")),
        "{config}"
    );
    let in_repo = sandbox.mkdir("shared");
    sandbox.write("shared/Cargo.toml", "[package]\nname = \"shared\"\n");
    let init = in_project(&sandbox, &in_repo, &["init", "--in-repo"]);
    assert_eq!(init["trusted"], true);
    assert!(in_repo.join(".agent-runner").join("project.toml").is_file());

    let moved = in_project(&sandbox, &in_repo, &["project", "config", "--move-out"]);
    assert!(
        moved["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("shared.toml")),
        "{moved}"
    );
    assert!(!in_repo.join(".agent-runner").exists());
    let config = in_project(&sandbox, &in_repo, &["project", "config"]);
    assert_eq!(config["source"], "external");
    assert!(
        config["config"]["verify"]
            .as_array()
            .is_some_and(|verify| !verify.is_empty()),
        "{config}"
    );
}

#[test]
fn an_unapproved_repository_configuration_stays_in_the_repository() {
    let sandbox = Sandbox::new();
    let root = project(&sandbox);
    in_project(&sandbox, &root, &["project", "add", "."]);
    let file = sandbox.write(
        "app/.agent-runner/project.toml",
        "[[verify]]\nname = \"test\"\nrun = \"echo hi\"\n",
    );
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["project", "config", "--move-out"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("has not been approved"));
    assert!(file.is_file());
}

#[test]
fn prompts_are_versioned() {
    let sandbox = Sandbox::new();
    let root = project(&sandbox);
    in_project(&sandbox, &root, &["project", "add", "."]);
    let spec = sandbox.write("app/SPEC.md", "Build a login page.\n");
    let first = in_project(&sandbox, &root, &["prompt", "import", &path_str(&spec)]);
    assert_eq!(first["created_version"], 1);
    std::fs::write(&spec, "Build a login page.\nAdd password reset.\n").expect("write");
    let second = in_project(&sandbox, &root, &["prompt", "import", &path_str(&spec)]);
    assert_eq!(second["created_version"], 2);
    let diff = in_project(&sandbox, &root, &["prompt", "diff", "SPEC", "1", "2"]);
    assert_eq!(diff["changes"][0], "+ Add password reset.");
}

#[test]
fn blocked_tasks_do_not_stall_independent_work() {
    let sandbox = Sandbox::new();
    let root = project(&sandbox);
    in_project(&sandbox, &root, &["project", "add", "."]);
    let a = in_project(
        &sandbox,
        &root,
        &["task", "add", "Needs credentials", "--priority", "critical"],
    );
    let a_key = a["key"].as_str().expect("key").to_string();
    in_project(
        &sandbox,
        &root,
        &[
            "task",
            "add",
            "Depends on A",
            "--priority",
            "critical",
            "--depends-on",
            &a_key,
        ],
    );
    in_project(
        &sandbox,
        &root,
        &["task", "add", "Independent", "--priority", "low"],
    );
    in_project(
        &sandbox,
        &root,
        &["task", "block", &a_key, "-r", "waiting for API key"],
    );
    let next = in_project(&sandbox, &root, &["task", "next"]);
    assert_eq!(next["task"]["title"], "Independent");
    assert_eq!(next["blocked_count"], 2);
}
