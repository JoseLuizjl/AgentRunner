mod common;

use common::{Sandbox, path_str};
use predicates::prelude::*;

fn seed_workspace(sandbox: &Sandbox) {
    sandbox.write(
        "projects/web/package.json",
        r#"{"description":"Storefront","dependencies":{"react":"19"}}"#,
    );
    sandbox.write("projects/web/AGENTS.md", "Use pnpm.");
    sandbox.write(
        "projects/api/Cargo.toml",
        "[package]\nname = \"api\"\n[dependencies]\naxum = \"0.8\"\n",
    );
    sandbox.write("projects/api/src/main.rs", "fn main() {}");
    sandbox.write(
        "projects/api/docs/ARCHITECTURE.md",
        "# Architecture\n\nLayers.",
    );
    sandbox.mkdir("projects/empty-folder");
}

#[test]
fn workspace_scan_registers_projects_once() {
    let sandbox = Sandbox::new();
    seed_workspace(&sandbox);
    let workspace = path_str(&sandbox.path("projects"));
    let added = sandbox.json(&["workspace", "add", &workspace]);
    assert_eq!(added["scan"]["added"].as_array().expect("added").len(), 2);
    let rescan = sandbox.json(&["workspace", "scan"]);
    assert_eq!(rescan[0]["added"].as_array().expect("added").len(), 0);
    let projects = sandbox.json(&["project", "list"]);
    let slugs: Vec<&str> = projects
        .as_array()
        .expect("projects")
        .iter()
        .filter_map(|entry| entry["project"]["slug"].as_str())
        .collect();
    assert_eq!(slugs, vec!["api", "web"]);
}

#[test]
fn project_inspect_reports_instructions_and_stack() {
    let sandbox = Sandbox::new();
    seed_workspace(&sandbox);
    sandbox.json(&["workspace", "add", &path_str(&sandbox.path("projects"))]);
    let web = sandbox.json(&["project", "inspect", "web"]);
    assert_eq!(web["project"]["description"], "Storefront");
    let documents = web["documents"].as_array().expect("documents");
    assert!(
        documents
            .iter()
            .any(|doc| doc["kind"] == "instructions" && doc["path"] == "AGENTS.md")
    );
    let api = sandbox.json(&["project", "inspect", "api"]);
    let profiles = api["project"]["profiles"].as_array().expect("profiles");
    assert!(profiles.iter().any(|profile| profile == "backend"));
}

#[test]
fn project_is_resolved_from_current_directory() {
    let sandbox = Sandbox::new();
    seed_workspace(&sandbox);
    sandbox.json(&["project", "add", &path_str(&sandbox.path("projects/api"))]);
    let output = sandbox
        .cmd()
        .current_dir(sandbox.path("projects/api/src"))
        .args(["--json", "project", "inspect"])
        .output()
        .expect("run");
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["project"]["slug"], "api");
}

#[test]
fn unregistered_directory_exits_with_not_found() {
    let sandbox = Sandbox::new();
    sandbox
        .cmd()
        .args(["project", "inspect"])
        .assert()
        .code(3)
        .stderr(predicate::str::contains("not inside a registered project"));
}

#[test]
fn moved_projects_are_reported_missing_and_can_be_relocated() {
    let sandbox = Sandbox::new();
    seed_workspace(&sandbox);
    sandbox.json(&["project", "add", &path_str(&sandbox.path("projects/web"))]);
    std::fs::rename(
        sandbox.path("projects/web"),
        sandbox.path("projects/web-renamed"),
    )
    .expect("rename");
    let projects = sandbox.json(&["project", "list"]);
    assert_eq!(projects[0]["project"]["state"], "missing");
    sandbox.json(&[
        "project",
        "move",
        "web",
        &path_str(&sandbox.path("projects/web-renamed")),
    ]);
    let projects = sandbox.json(&["project", "list"]);
    assert_eq!(projects[0]["project"]["state"], "active");
}

#[test]
fn removal_requires_confirmation() {
    let sandbox = Sandbox::new();
    seed_workspace(&sandbox);
    sandbox.json(&["project", "add", &path_str(&sandbox.path("projects/api"))]);
    sandbox
        .cmd()
        .args(["project", "remove", "api"])
        .assert()
        .code(6);
    sandbox
        .cmd()
        .args(["project", "remove", "api", "--yes"])
        .assert()
        .success();
    assert!(sandbox.path("projects/api/Cargo.toml").exists());
}
