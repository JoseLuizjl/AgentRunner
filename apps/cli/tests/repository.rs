mod common;

use common::{Sandbox, path_str};

fn git(root: &std::path::Path, args: &[&str]) {
    let status = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .status()
        .expect("git");
    assert!(status.success(), "git {args:?}");
}

fn repository(sandbox: &Sandbox) -> std::path::PathBuf {
    let root = sandbox.mkdir("repo");
    sandbox.write("repo/Cargo.toml", "[package]\nname = \"repo\"\n");
    git(&root, &["init", "-q", "-b", "main"]);
    git(&root, &["config", "user.email", "test@example.com"]);
    git(&root, &["config", "user.name", "Test"]);
    git(&root, &["config", "commit.gpgsign", "false"]);
    git(&root, &["add", "Cargo.toml"]);
    git(&root, &["commit", "-q", "-m", "feat: initial"]);
    sandbox.json(&["project", "add", &path_str(&root)]);
    root
}

#[test]
fn repo_commands_report_local_git_state() {
    if git_available() {
        let sandbox = Sandbox::new();
        let root = repository(&sandbox);
        sandbox.write("repo/new.txt", "x");
        let status = sandbox.json(&["--project", "repo", "repo", "status"]);
        assert_eq!(status[0]["status"]["branch"], "main");
        assert_eq!(status[0]["status"]["changes"][0]["path"], "new.txt");
        let log = sandbox.json(&["--project", "repo", "repo", "log"]);
        assert_eq!(log["commits"][0]["subject"], "feat: initial");
        let branches = sandbox.json(&["--project", "repo", "repo", "branches"]);
        assert_eq!(branches[0]["branches"][0]["name"], "main");
        assert!(root.exists());
    }
}

#[test]
fn github_commands_explain_missing_remotes() {
    if git_available() {
        let sandbox = Sandbox::new();
        let root = repository(&sandbox);
        let output = sandbox
            .cmd()
            .current_dir(&root)
            .args(["github", "issues"])
            .output()
            .expect("run");
        assert_eq!(output.status.code(), Some(3));
        assert!(String::from_utf8_lossy(&output.stderr).contains("origin"));
        git(
            &root,
            &[
                "remote",
                "add",
                "origin",
                "https://gitlab.com/acme/repo.git",
            ],
        );
        let output = sandbox
            .cmd()
            .current_dir(&root)
            .args(["github", "status"])
            .output()
            .expect("run");
        assert!(String::from_utf8_lossy(&output.stderr).contains("not a GitHub repository"));
    }
}

fn git_available() -> bool {
    std::process::Command::new("git")
        .arg("--version")
        .output()
        .is_ok()
}
