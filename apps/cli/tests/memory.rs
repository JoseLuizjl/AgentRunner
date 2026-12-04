mod common;

use common::{Sandbox, path_str};

fn json_at(sandbox: &Sandbox, project: &str, args: &[&str]) -> serde_json::Value {
    let output = sandbox
        .cmd()
        .args(["--json", "--project", project])
        .args(args)
        .output()
        .expect("run");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

fn two_projects(sandbox: &Sandbox) {
    sandbox.write("alpha/Cargo.toml", "[package]\nname = \"alpha\"\n");
    sandbox.write(
        "alpha/docs/ARCHITECTURE.md",
        "# Architecture\n\nThe ingest pipeline batches writes.",
    );
    sandbox.write("beta/package.json", "{}");
    sandbox.json(&["project", "add", &path_str(&sandbox.path("alpha"))]);
    sandbox.json(&["project", "add", &path_str(&sandbox.path("beta"))]);
}

#[test]
fn scenario_f_memory_and_tasks_stay_isolated_between_projects() {
    let sandbox = Sandbox::new();
    two_projects(&sandbox);
    let saved = json_at(
        &sandbox,
        "alpha",
        &[
            "memory",
            "add",
            "Batch size",
            "-b",
            "Ingest uses batches of 500 rows",
            "-k",
            "architectural",
        ],
    );
    assert_eq!(saved["created"], true);
    let duplicate = json_at(
        &sandbox,
        "alpha",
        &[
            "memory",
            "add",
            "batch size",
            "-b",
            "Ingest uses batches of 500 rows",
            "-k",
            "architectural",
        ],
    );
    assert_eq!(duplicate["created"], false);
    json_at(&sandbox, "beta", &["task", "add", "Beta-only task"]);
    assert_eq!(
        json_at(&sandbox, "alpha", &["memory", "search", "batches"])
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        json_at(&sandbox, "beta", &["memory", "search", "batches"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    assert_eq!(
        json_at(&sandbox, "alpha", &["task", "list"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    let id = saved["memory"]["id"].as_i64().expect("id").to_string();
    sandbox
        .cmd()
        .args(["--project", "beta", "memory", "forget", &id])
        .assert()
        .code(3);
}

#[test]
fn context_retrieval_is_progressive() {
    let sandbox = Sandbox::new();
    two_projects(&sandbox);
    json_at(
        &sandbox,
        "alpha",
        &[
            "task",
            "add",
            "Tune the ingest pipeline",
            "-a",
            "Throughput improves",
        ],
    );
    let hits = json_at(&sandbox, "alpha", &["context", "search", "ingest pipeline"]);
    let references: Vec<&str> = hits
        .as_array()
        .expect("hits")
        .iter()
        .filter_map(|hit| hit["reference"].as_str())
        .collect();
    assert!(
        references.contains(&"doc:docs/ARCHITECTURE.md"),
        "{references:?}"
    );
    let document = json_at(
        &sandbox,
        "alpha",
        &["context", "get", "doc:docs/ARCHITECTURE.md"],
    );
    assert!(
        document["body"]
            .as_str()
            .expect("body")
            .contains("batches writes")
    );
    sandbox
        .cmd()
        .args([
            "--project",
            "alpha",
            "context",
            "get",
            "doc:../beta/package.json",
        ])
        .assert()
        .failure();
    let packet = json_at(&sandbox, "alpha", &["context", "show"]);
    // A new task with no earlier attempts, prerequisites or matching memory needs nothing beyond
    // the task itself; the agent reads the repository on its own.
    assert_eq!(
        packet["packet"]["total_tokens"].as_u64(),
        Some(0),
        "{packet}"
    );
    let handoff = json_at(&sandbox, "alpha", &["context", "handoff"]);
    assert!(
        handoff["handoff"]
            .as_str()
            .expect("text")
            .contains("Tune the ingest pipeline")
    );
}

#[test]
fn memories_can_be_exported_and_marked_stale() {
    let sandbox = Sandbox::new();
    two_projects(&sandbox);
    let saved = json_at(
        &sandbox,
        "alpha",
        &[
            "memory",
            "add",
            "Old note",
            "-b",
            "Temporary workaround",
            "-k",
            "episodic",
        ],
    );
    let id = saved["memory"]["id"].as_i64().expect("id").to_string();
    json_at(&sandbox, "alpha", &["memory", "stale", &id]);
    let shown = json_at(&sandbox, "alpha", &["memory", "show", &id]);
    assert_eq!(shown["stale"], true);
    let target = sandbox.path("memories.json");
    json_at(
        &sandbox,
        "alpha",
        &["memory", "export", "-o", &path_str(&target)],
    );
    let exported: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(target).expect("read")).expect("json");
    assert_eq!(exported["memories"].as_array().map(Vec::len), Some(1));
}
