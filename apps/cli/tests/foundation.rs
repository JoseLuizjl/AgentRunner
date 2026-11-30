mod common;

use common::Sandbox;
use predicates::prelude::*;

#[test]
fn doctor_reports_database_and_tools() {
    let sandbox = Sandbox::new();
    let checks = sandbox.json(&["doctor"]);
    let names: Vec<&str> = checks
        .as_array()
        .expect("array")
        .iter()
        .filter_map(|check| check["name"].as_str())
        .collect();
    assert!(names.contains(&"database"));
    assert!(names.contains(&"git"));
    let database = checks
        .as_array()
        .expect("array")
        .iter()
        .find(|check| check["name"] == "database")
        .expect("database check");
    assert_eq!(database["status"], "ok");
}

#[test]
fn data_paths_live_under_the_configured_home() {
    let sandbox = Sandbox::new();
    let paths = sandbox.json(&["data", "paths"]);
    let database = paths["database"].as_str().expect("database path");
    assert!(database.starts_with(&sandbox.home.path().to_string_lossy().to_string()));
}

#[test]
fn backup_and_integrity_check() {
    let sandbox = Sandbox::new();
    let destination = sandbox.path("copy.db");
    sandbox
        .cmd()
        .args(["data", "backup", "--output"])
        .arg(&destination)
        .assert()
        .success();
    assert!(destination.exists());
    sandbox
        .cmd()
        .args(["data", "check"])
        .assert()
        .success()
        .stdout(predicate::str::contains("healthy"));
}

#[test]
fn completions_are_generated() {
    let sandbox = Sandbox::new();
    sandbox
        .cmd()
        .args(["completions", "bash"])
        .assert()
        .success()
        .stdout(predicate::str::contains("agent-runner"));
}
