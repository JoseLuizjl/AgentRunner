mod common;

use common::{Sandbox, path_str};

fn requests(lines: &[serde_json::Value]) -> String {
    lines.iter().map(|line| line.to_string() + "\n").collect()
}

fn responses(stdout: &[u8]) -> Vec<serde_json::Value> {
    String::from_utf8_lossy(stdout)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("json-rpc line"))
        .collect()
}

fn tool_text(response: &serde_json::Value) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn mcp_server_speaks_json_rpc_and_enforces_verification() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/Cargo.toml", "[package]\nname = \"app\"\n");
    sandbox.json(&["project", "add", &path_str(&root)]);
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["task", "add", "Wire the parser"])
        .assert()
        .success();

    let input = requests(&[
        serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "1" } } }),
        serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": { "name": "project_status", "arguments": {} } }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": { "name": "task_complete", "arguments": { "key": "APP-1" } } }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": { "name": "memory_add", "arguments": { "title": "Parser choice", "body": "Hand-written recursive descent", "kind": "architectural" } } }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 6, "method": "unknown/method" }),
    ]);
    let output = sandbox
        .cmd()
        .current_dir(&root)
        .args(["mcp", "serve"])
        .write_stdin(input)
        .output()
        .expect("run");
    assert!(output.status.success());
    let replies = responses(&output.stdout);
    assert_eq!(replies.len(), 6, "notifications get no reply");
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[0]["result"]["serverInfo"]["name"], "agent-runner");
    let tools = replies[1]["result"]["tools"].as_array().expect("tools");
    assert!(tools.iter().any(|tool| tool["name"] == "task_complete"));
    assert!(tool_text(&replies[2]).contains("Wire the parser"));
    assert_eq!(replies[3]["result"]["isError"], true);
    assert!(tool_text(&replies[3]).contains("no trusted verification commands"));
    assert!(tool_text(&replies[4]).contains("\"created\": true"));
    assert_eq!(replies[5]["error"]["code"], -32601);

    sandbox.write(
        "app/.agent-runner/project.toml",
        "[[verify]]\nname = \"lint\"\nrun = \"exit 1\"\nrequired = false\n",
    );
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["project", "trust", "--yes"])
        .assert()
        .success();
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["task", "done", "APP-1", "--verify"])
        .assert()
        .failure();
    let request = requests(&[
        serde_json::json!({"jsonrpc":"2.0","id":8,"method":"tools/call","params":{"name":"task_complete","arguments":{"key":"APP-1"}}}),
    ]);
    let output = sandbox
        .cmd()
        .current_dir(&root)
        .args(["mcp", "serve"])
        .write_stdin(request)
        .output()
        .expect("serve");
    assert!(tool_text(&responses(&output.stdout)[0]).contains("marked as required"));

    sandbox.write(
        "app/.agent-runner/project.toml",
        "[[verify]]\nname = \"ok\"\nrun = \"echo verified\"\n",
    );
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["project", "trust", "--yes"])
        .assert()
        .success();
    let complete = requests(&[
        serde_json::json!({ "jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": { "name": "task_complete", "arguments": { "key": "APP-1", "summary": "parser wired" } } }),
    ]);
    let output = sandbox
        .cmd()
        .current_dir(&root)
        .args(["mcp", "serve"])
        .write_stdin(complete)
        .output()
        .expect("run");
    let replies = responses(&output.stdout);
    assert!(
        tool_text(&replies[0]).contains("\"completed\": true"),
        "{}",
        tool_text(&replies[0])
    );
    let task = sandbox.json(&["--project", "app", "task", "show", "APP-1"]);
    assert_eq!(task["task"]["completion_source"], "verified");
}

#[test]
fn scenario_b_claude_hooks_record_sessions_and_inject_context() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/package.json", "{}");
    sandbox.json(&["project", "add", &path_str(&root)]);
    sandbox.json(&["--project", "app", "project", "set", "--mode", "assisted"]);
    sandbox.json(&["--project", "app", "task", "add", "Fix login redirect"]);
    let transcript = sandbox.write(
        "transcript.jsonl",
        "{\"type\":\"assistant\",\"message\":{\"model\":\"claude-opus-5-5\",\"usage\":{\"input_tokens\":40,\"output_tokens\":12},\"content\":[{\"type\":\"tool_use\",\"name\":\"Edit\",\"input\":{\"file_path\":\"src/login.ts\"}}]}}\n",
    );
    let start = serde_json::json!({ "hook_event_name": "SessionStart", "session_id": "native-123", "cwd": path_str(&root), "transcript_path": path_str(&transcript), "source": "startup" });
    let output = sandbox
        .cmd()
        .args(["hook", "claude"])
        .write_stdin(start.to_string())
        .output()
        .expect("run");
    assert!(output.status.success());
    let injected = String::from_utf8_lossy(&output.stdout);
    assert!(injected.contains("Fix login redirect"), "{injected}");

    let end = serde_json::json!({ "hook_event_name": "SessionEnd", "session_id": "native-123", "cwd": path_str(&root), "transcript_path": path_str(&transcript), "reason": "exit" });
    sandbox
        .cmd()
        .args(["hook", "claude"])
        .write_stdin(end.to_string())
        .assert()
        .success();
    let sessions = sandbox.json(&["--project", "app", "session", "list"]);
    let session = &sessions[0];
    assert_eq!(session["origin"], "hook");
    assert_eq!(session["status"], "succeeded");
    assert_eq!(session["usage"]["input_tokens"], 40);
    assert_eq!(session["files_changed"][0], "src/login.ts");

    let outside = serde_json::json!({ "hook_event_name": "SessionStart", "session_id": "other", "cwd": path_str(sandbox.home.path()) });
    let output = sandbox
        .cmd()
        .args(["hook", "claude"])
        .write_stdin(outside.to_string())
        .output()
        .expect("run");
    assert!(output.status.success());
    assert!(
        output.stdout.is_empty(),
        "unregistered directories are left alone"
    );
}

#[test]
fn mcp_cannot_change_tasks_owned_by_a_run() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/Cargo.toml", "[package]\nname = \"app\"\n");
    sandbox.write(
        "app/.agent-runner/project.toml",
        "[[verify]]\nname = \"ok\"\nrun = \"echo verified\"\n",
    );
    sandbox.json(&["project", "add", &path_str(&root)]);
    sandbox
        .cmd()
        .current_dir(&root)
        .args(["project", "trust", "--yes"])
        .assert()
        .success();
    sandbox.json(&["--project", "app", "task", "add", "Wire the parser"]);
    let paths = sandbox.json(&["data", "paths"]);
    let database = paths["database"].as_str().expect("database path");
    {
        let mut store =
            agent_runner_store::Store::open(std::path::Path::new(database)).expect("store");
        let project = store.find_project("app").expect("project");
        let task = store.task_by_key(project.id, "APP-1").expect("task");
        assert!(
            store
                .acquire_lease(
                    task.id,
                    "run-1234",
                    chrono::Utc::now() + chrono::Duration::minutes(10),
                    None
                )
                .expect("lease")
        );
    }
    let input = requests(&[
        serde_json::json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "task_complete", "arguments": { "key": "APP-1" } } }),
        serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": { "name": "task_block", "arguments": { "key": "APP-1", "reason": "stuck" } } }),
    ]);
    let output = sandbox
        .cmd()
        .current_dir(&root)
        .args(["mcp", "serve"])
        .write_stdin(input)
        .output()
        .expect("run");
    let replies = responses(&output.stdout);
    for reply in &replies {
        assert_eq!(reply["result"]["isError"], true);
        assert!(
            tool_text(reply).contains("being worked on by an Agent Runner run"),
            "{}",
            tool_text(reply)
        );
    }
    let task = sandbox.json(&["--project", "app", "task", "show", "APP-1"]);
    assert_eq!(task["task"]["status"], "running");
}

#[test]
fn hooks_ignore_sessions_started_by_agent_runner() {
    let sandbox = Sandbox::new();
    let root = sandbox.mkdir("app");
    sandbox.write("app/package.json", "{}");
    sandbox.json(&["project", "add", &path_str(&root)]);
    sandbox.json(&["--project", "app", "project", "set", "--mode", "assisted"]);
    let start = serde_json::json!({ "hook_event_name": "SessionStart", "session_id": "managed-1", "cwd": path_str(&root) });
    let output = sandbox
        .cmd()
        .env("AGENT_RUNNER_SESSION", "1")
        .args(["hook", "claude"])
        .write_stdin(start.to_string())
        .output()
        .expect("run");
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    let sessions = sandbox.json(&["--project", "app", "session", "list"]);
    assert_eq!(sessions.as_array().map(Vec::len), Some(0));
}
