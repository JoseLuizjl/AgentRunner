mod common;

use common::{Sandbox, path_str};

const ROADMAP: &str = "# Roadmap\n\n## Phase 1: Core\n\n- [ ] Storage layer (P1)\n  - [ ] Data survives restarts\n- [ ] API endpoints (depends on: Storage layer)\n\n## Phase 2: UI\n\n- [ ] Dashboard page\n";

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
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("json")
}

#[test]
fn plan_import_previews_applies_and_reimports_incrementally() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/Cargo.toml", "[package]\nname = \"app\"\n");
    let roadmap = sandbox.write("app/ROADMAP.md", ROADMAP);
    json_in(&sandbox, &root, &["project", "add", "."]);
    let roadmap = path_str(&roadmap);

    let preview = json_in(&sandbox, &root, &["plan", "--import", &roadmap]);
    assert_eq!(preview["applied"], false);
    assert_eq!(preview["plan"]["tasks"].as_array().map(Vec::len), Some(3));
    assert_eq!(
        json_in(&sandbox, &root, &["task", "list"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );

    let applied = json_in(&sandbox, &root, &["plan", "--import", &roadmap, "--apply"]);
    assert_eq!(
        applied["report"]["tasks_created"].as_array().map(Vec::len),
        Some(3)
    );
    assert_eq!(applied["report"]["milestones_created"], 2);
    assert_eq!(applied["report"]["dependencies_created"], 1);

    let next = json_in(&sandbox, &root, &["task", "next"]);
    assert_eq!(next["task"]["title"], "Storage layer");
    assert_eq!(
        next["task"]["acceptance_criteria"][0],
        "Data survives restarts"
    );
    assert!(
        next["task"]["source_refs"][0]
            .as_str()
            .expect("source")
            .starts_with("ROADMAP.md:")
    );

    std::fs::write(
        sandbox.path("app/ROADMAP.md"),
        format!("{ROADMAP}- [ ] Settings page\n"),
    )
    .expect("edit");
    let again = json_in(&sandbox, &root, &["plan", "--import", &roadmap, "--apply"]);
    assert_eq!(
        again["report"]["tasks_created"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(
        json_in(&sandbox, &root, &["task", "list"])
            .as_array()
            .map(Vec::len),
        Some(4)
    );
}

#[test]
fn plan_imports_directories_and_versions_prompts() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/package.json", "{}");
    sandbox.write(
        "app/GUIDE/01-setup.md",
        "# Setup\n\n- [ ] Install tooling\n",
    );
    sandbox.write("app/GUIDE/02-build.md", "# Build\n\n- [ ] Compile assets\n");
    let prompt = sandbox.write(
        "app/PROMPT.md",
        "# Product\n\n## Requirements\n\n- Works offline\n",
    );
    json_in(&sandbox, &root, &["project", "add", "."]);
    let guide = json_in(
        &sandbox,
        &root,
        &[
            "plan",
            "--import",
            &path_str(&sandbox.path("app/GUIDE")),
            "--apply",
        ],
    );
    assert_eq!(
        guide["report"]["tasks_created"].as_array().map(Vec::len),
        Some(2)
    );
    let planned = json_in(
        &sandbox,
        &root,
        &["plan", "--prompt", &path_str(&prompt), "--apply"],
    );
    assert_eq!(planned["report"]["requirements_created"], 1);
    let prompts = json_in(&sandbox, &root, &["prompt", "list"]);
    assert_eq!(prompts[0]["name"], "PROMPT");
}

#[test]
fn source_identity_does_not_depend_on_the_import_entry_point() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/package.json", "{}");
    sandbox.write("app/GUIDE/setup.md", "# Setup\n\n- [ ] Install tooling\n");
    sandbox.write("app/backend/SPEC.md", "# Spec\n\n- [ ] Shared title\n");
    sandbox.write("app/frontend/SPEC.md", "# Spec\n\n- [ ] Shared title\n");
    json_in(&sandbox, &root, &["project", "add", "."]);
    let direct = json_in(
        &sandbox,
        &root,
        &[
            "plan",
            "--import",
            &path_str(&sandbox.path("app/GUIDE/setup.md")),
            "--apply",
        ],
    );
    assert_eq!(
        direct["report"]["tasks_created"].as_array().map(Vec::len),
        Some(1)
    );
    let via_directory = json_in(
        &sandbox,
        &root,
        &[
            "plan",
            "--import",
            &path_str(&sandbox.path("app/GUIDE")),
            "--apply",
        ],
    );
    assert_eq!(
        via_directory["report"]["tasks_created"]
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    json_in(
        &sandbox,
        &root,
        &[
            "plan",
            "--import",
            &path_str(&sandbox.path("app/backend/SPEC.md")),
            "--apply",
        ],
    );
    let second = json_in(
        &sandbox,
        &root,
        &[
            "plan",
            "--import",
            &path_str(&sandbox.path("app/frontend/SPEC.md")),
            "--apply",
        ],
    );
    assert_eq!(
        second["report"]["tasks_created"].as_array().map(Vec::len),
        Some(1)
    );
}

#[test]
fn previewing_a_prompt_does_not_store_it() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/package.json", "{}");
    let prompt = sandbox.write("app/PROMPT.md", "# Product\n\n- [ ] Build it\n");
    json_in(&sandbox, &root, &["project", "add", "."]);
    json_in(&sandbox, &root, &["plan", "--prompt", &path_str(&prompt)]);
    assert_eq!(
        json_in(&sandbox, &root, &["prompt", "list"])
            .as_array()
            .map(Vec::len),
        Some(0)
    );
    json_in(
        &sandbox,
        &root,
        &["plan", "--prompt", &path_str(&prompt), "--apply"],
    );
    assert_eq!(
        json_in(&sandbox, &root, &["prompt", "list"])
            .as_array()
            .map(Vec::len),
        Some(1)
    );
}
