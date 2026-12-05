use agent_runner_config::AppPaths;
use agent_runner_server::{ServerState, router};
use agent_runner_store::{NewProject, NewTask, Store};
use axum::body::{Body, to_bytes};
use axum::http::{Method, Request, StatusCode, header};
use tower::ServiceExt;

const PORT: u16 = 43871;
const TOKEN: &str = "test-token";

fn setup() -> (tempfile::TempDir, ServerState) {
    let dir = tempfile::tempdir().expect("tempdir");
    let paths = AppPaths::rooted(dir.path());
    let root = dir.path().join("project");
    std::fs::create_dir_all(&root).expect("mkdir");
    std::fs::write(root.join("README.md"), "# Demo\n\nDemo project.").expect("write");
    let mut store = Store::open(&paths.database()).expect("store");
    let project = store
        .insert_project(&NewProject {
            name: "Demo".into(),
            root_path: root.to_string_lossy().to_string(),
            ..NewProject::default()
        })
        .expect("project");
    let blocker = store
        .create_task(project.id, &NewTask::titled("Choose a currency"))
        .expect("task");
    let dependent = store
        .create_task(project.id, &NewTask::titled("Convert totals"))
        .expect("task");
    store.add_dependency(dependent.id, blocker.id).expect("dep");
    store
        .transition_task(
            blocker.id,
            agent_runner_core::TaskStatus::Blocked,
            Some("Needs a product decision"),
            "user",
            None,
            None,
        )
        .expect("block");
    let state = ServerState {
        database: paths.database(),
        paths,
        token: std::sync::Arc::new(TOKEN.into()),
        port: PORT,
        launcher: None,
    };
    (dir, state)
}

fn request(method: Method, uri: &str, host: &str, token: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, host);
    if let Some(token) = token {
        builder = builder.header(header::COOKIE, format!("agent_runner_session={token}"));
    }
    builder.body(Body::empty()).expect("request")
}

async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), 1 << 20).await.expect("body");
    serde_json::from_slice(&bytes).expect("json")
}

#[tokio::test]
async fn rejects_foreign_hosts_missing_tokens_and_writes() {
    let (_dir, state) = setup();
    let app = router(state);
    let host = format!("127.0.0.1:{PORT}");
    let foreign = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/v1/overview",
            "attacker.example:43871",
            Some(TOKEN),
        ))
        .await
        .expect("call");
    assert_eq!(foreign.status(), StatusCode::MISDIRECTED_REQUEST);
    let anonymous = app
        .clone()
        .oneshot(request(Method::GET, "/api/v1/overview", &host, None))
        .await
        .expect("call");
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let wrong = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/v1/overview",
            &host,
            Some("nope"),
        ))
        .await
        .expect("call");
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let write = app
        .clone()
        .oneshot(request(
            Method::POST,
            "/api/v1/overview",
            &host,
            Some(TOKEN),
        ))
        .await
        .expect("call");
    assert_eq!(write.status(), StatusCode::FORBIDDEN);
    let page_write = app
        .clone()
        .oneshot(request(Method::POST, "/", &host, Some(TOKEN)))
        .await
        .expect("call");
    assert_eq!(page_write.status(), StatusCode::METHOD_NOT_ALLOWED);
    let exchange = app
        .clone()
        .oneshot(request(
            Method::GET,
            &format!("/?token={TOKEN}"),
            &host,
            None,
        ))
        .await
        .expect("call");
    assert_eq!(exchange.status(), StatusCode::SEE_OTHER);
    let cookie = exchange
        .headers()
        .get(header::SET_COOKIE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
    assert_eq!(
        exchange
            .headers()
            .get(header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/")
    );
    let ok = app
        .oneshot(request(Method::GET, "/api/v1/health", &host, Some(TOKEN)))
        .await
        .expect("call");
    assert_eq!(ok.status(), StatusCode::OK);
    assert!(ok.headers().get(header::CONTENT_SECURITY_POLICY).is_some());
}

#[tokio::test]
async fn serves_project_views_from_the_store() {
    let (_dir, state) = setup();
    let app = router(state);
    let host = format!("localhost:{PORT}");
    let overview = json(
        app.clone()
            .oneshot(request(Method::GET, "/api/v1/overview", &host, Some(TOKEN)))
            .await
            .expect("call"),
    )
    .await;
    let project = &overview["projects"][0];
    assert_eq!(project["slug"], "demo");
    assert_eq!(project["status"], "needs_you");
    assert!(
        project["sentence"]
            .as_str()
            .expect("sentence")
            .contains("blocks 1 task")
    );
    let details = json(
        app.clone()
            .oneshot(request(
                Method::GET,
                "/api/v1/projects/demo",
                &host,
                Some(TOKEN),
            ))
            .await
            .expect("call"),
    )
    .await;
    assert_eq!(details["blocked"][0]["holds"], 1);
    assert_eq!(details["about"]["gates"], 0);
    assert_eq!(details["about"]["gates_trusted"], false);
    let tasks = json(
        app.clone()
            .oneshot(request(
                Method::GET,
                "/api/v1/projects/demo/tasks",
                &host,
                Some(TOKEN),
            ))
            .await
            .expect("call"),
    )
    .await;
    assert_eq!(tasks["tasks"][1]["readiness"], "blocked_by_dependency");
    let missing = app
        .clone()
        .oneshot(request(
            Method::GET,
            "/api/v1/projects/nope",
            &host,
            Some(TOKEN),
        ))
        .await
        .expect("call");
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
    let traversal = app
        .oneshot(request(
            Method::GET,
            "/api/v1/projects/demo/document?path=../../secret.txt",
            &host,
            Some(TOKEN),
        ))
        .await
        .expect("call");
    assert!(traversal.status().is_client_error());
}

#[tokio::test]
async fn change_stream_reports_mutations_that_add_no_events() {
    use futures_util::StreamExt;

    let (_dir, state) = setup();
    let database = state.database.clone();
    let host = format!("127.0.0.1:{PORT}");
    let response = router(state)
        .oneshot(request(Method::GET, "/api/v1/events", &host, Some(TOKEN)))
        .await
        .expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    let mut body = response.into_body().into_data_stream();

    tokio::task::spawn_blocking(move || {
        let mut store = Store::open(&database).expect("store");
        let project = store.find_project("demo").expect("project");
        assert_eq!(store.latest_event_id().expect("events"), 0);
        store
            .create_task(project.id, &NewTask::titled("Added from the CLI"))
            .expect("task");
    })
    .await
    .expect("mutate");

    let received = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        let mut text = String::new();
        while let Some(chunk) = body.next().await {
            text.push_str(&String::from_utf8_lossy(&chunk.expect("chunk")));
            if text.contains("event: change") {
                return text;
            }
        }
        text
    })
    .await
    .expect("a change notification within 10 seconds");
    assert!(received.contains("event: change"), "{received}");
}

#[tokio::test]
async fn session_events_are_paged_after_the_last_seen_id() {
    let (_dir, state) = setup();
    let session_id = {
        let mut store = Store::open(&state.database).expect("store");
        let project = store.find_project("demo").expect("project");
        let session = store
            .create_session(&agent_runner_store::NewSession {
                project_id: project.id,
                run_id: None,
                task_id: None,
                provider: "codex".into(),
                model: None,
                origin: agent_runner_core::SessionOrigin::AgentRunner,
                objective: Some("Convert totals".into()),
                attempt: 1,
                log_path: None,
                native_session_id: None,
                start_tree: None,
            })
            .expect("session");
        for (kind, message) in [
            ("agent.message", "Reading the totals module"),
            ("agent.command", "cargo test"),
            ("task.checkpoint", "tests pass"),
        ] {
            store
                .add_event(&agent_runner_store::NewEvent {
                    project_id: Some(project.id),
                    session_id: Some(session.id.clone()),
                    kind: kind.into(),
                    message: message.into(),
                    payload: serde_json::json!({ "exit_code": 0 }),
                    ..Default::default()
                })
                .expect("event");
        }
        let orchestration = store
            .recent_events(Some(project.id), None, 50)
            .expect("events");
        assert!(
            orchestration.iter().all(|e| !e.kind.starts_with("agent.")),
            "agent activity stays out of the orchestration feed"
        );
        session.id
    };
    let app = router(state);
    let host = format!("localhost:{PORT}");
    let get = |uri: String| request(Method::GET, &uri, &host, Some(TOKEN));
    let all = json(
        app.clone()
            .oneshot(get(format!("/api/v1/sessions/{session_id}/events")))
            .await
            .expect("call"),
    )
    .await;
    let events = all["events"].as_array().expect("events");
    assert_eq!(events.len(), 3, "{all}");
    assert_eq!(events[1]["kind"], "agent.command");
    assert_eq!(events[1]["payload"]["exit_code"], 0);
    assert_eq!(all["more"], false);
    let diff = json(
        app.clone()
            .oneshot(get(format!("/api/v1/sessions/{session_id}/diff")))
            .await
            .expect("call"),
    )
    .await;
    assert!(
        diff["unavailable"]
            .as_str()
            .is_some_and(|r| r.contains("record")),
        "sessions without recorded trees explain why: {diff}"
    );
    assert_eq!(diff["files"].as_array().map(Vec::len), Some(0));
    let first_id = events[0]["id"].as_i64().expect("id");
    let later = json(
        app.clone()
            .oneshot(get(format!(
                "/api/v1/sessions/{session_id}/events?after={first_id}"
            )))
            .await
            .expect("call"),
    )
    .await;
    assert_eq!(later["events"].as_array().expect("events").len(), 2);
    let missing = app
        .oneshot(get("/api/v1/sessions/nope/events".into()))
        .await
        .expect("call");
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

fn change(
    method: Method,
    uri: &str,
    body: serde_json::Value,
    origin: Option<&str>,
) -> Request<Body> {
    let host = format!("127.0.0.1:{PORT}");
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, &host)
        .header(header::COOKIE, format!("agent_runner_session={TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-agent-runner-request", "1");
    if let Some(origin) = origin {
        builder = builder.header(header::ORIGIN, origin);
    }
    builder.body(Body::from(body.to_string())).expect("request")
}

#[tokio::test]
async fn runs_are_started_and_resumed_through_the_cli_with_checked_arguments() {
    use std::sync::{Arc, Mutex};

    let (_dir, mut state) = setup();
    let unavailable = router(state.clone())
        .oneshot(change(
            Method::POST,
            "/api/v1/projects/demo/runs",
            serde_json::json!({}),
            None,
        ))
        .await
        .expect("call");
    assert_eq!(unavailable.status(), StatusCode::SERVICE_UNAVAILABLE);

    let calls: Arc<Mutex<Vec<Vec<String>>>> = Arc::default();
    let recorded = calls.clone();
    state.launcher = Some(Arc::new(move |args: &[String]| {
        recorded.lock().expect("lock").push(args.to_vec());
        if args.iter().any(|arg| arg == "--milestone") {
            return Err(agent_runner_server::LaunchFailure {
                kind: "not_found".into(),
                message: "nothing to run: no actionable tasks".into(),
            });
        }
        Ok(serde_json::json!({ "run": { "id": "run-1" } }))
    }));
    let (database, app) = (state.database.clone(), router(state));
    let post = |uri: &str, body: serde_json::Value| {
        app.clone().oneshot(change(Method::POST, uri, body, None))
    };

    let started = post(
        "/api/v1/projects/demo/runs",
        serde_json::json!({ "provider": "codex", "tasks": ["dem-2", " "], "max_tasks": 1, "mode": "Managed", "isolate": true }),
    )
    .await
    .expect("call");
    assert_eq!(started.status(), StatusCode::OK);
    assert_eq!(json(started).await["run"]["id"], "run-1");
    assert_eq!(
        calls.lock().expect("lock")[0],
        [
            "--project",
            "demo",
            "start",
            "--detach",
            "--provider",
            "codex",
            "--task",
            "DEM-2",
            "--max-tasks",
            "1",
            "--run-mode",
            "managed",
            "--isolate"
        ]
    );

    for (body, status) in [
        (
            serde_json::json!({ "provider": "codex; rm -rf /" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            serde_json::json!({ "tasks": ["DEM-99"] }),
            StatusCode::NOT_FOUND,
        ),
        (
            serde_json::json!({ "max_tasks": 0 }),
            StatusCode::BAD_REQUEST,
        ),
        (
            serde_json::json!({ "mode": "--detach" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            serde_json::json!({ "branch": "main" }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let response = post("/api/v1/projects/demo/runs", body.clone())
            .await
            .expect("call");
        assert_eq!(response.status(), status, "{body}");
    }
    assert_eq!(
        calls.lock().expect("lock").len(),
        1,
        "rejected requests launch nothing"
    );

    let mut store = Store::open(&database).expect("store");
    let project = store.find_project("demo").expect("project");
    let milestone = store
        .create_milestone(
            project.id,
            &agent_runner_store::NewMilestone {
                title: "Pricing".into(),
                description: None,
                key: None,
                source_ref: None,
            },
        )
        .expect("milestone");
    let refused = post(
        "/api/v1/projects/demo/runs",
        serde_json::json!({ "milestone": milestone.key }),
    )
    .await
    .expect("call");
    assert_eq!(
        refused.status(),
        StatusCode::NOT_FOUND,
        "the CLI's error is passed on"
    );
    assert!(
        json(refused).await["error"]
            .as_str()
            .is_some_and(|m| m.contains("nothing to run"))
    );

    let mut new_run = |status| {
        store
            .create_run(&agent_runner_store::NewRun {
                project_id: project.id,
                provider: "codex".into(),
                workflow: "default".into(),
                mode: Default::default(),
                scope: Default::default(),
                budget: Default::default(),
                allow_provider_fallback: false,
                status,
            })
            .expect("run")
    };
    let run = new_run(agent_runner_core::RunStatus::Running);
    let paused = new_run(agent_runner_core::RunStatus::Paused);
    let busy = post("/api/v1/projects/demo/runs", serde_json::json!({}))
        .await
        .expect("call");
    assert_eq!(busy.status(), StatusCode::CONFLICT, "one run per checkout");
    let resume_running = post(
        &format!("/api/v1/runs/{}/resume", run.id),
        serde_json::json!({}),
    )
    .await
    .expect("call");
    assert_eq!(resume_running.status(), StatusCode::CONFLICT);
    let resumed = post(
        &format!("/api/v1/runs/{}/resume", paused.id),
        serde_json::json!({}),
    )
    .await
    .expect("call");
    assert_eq!(resumed.status(), StatusCode::OK);
    assert_eq!(
        calls.lock().expect("lock").last().cloned().expect("call"),
        ["resume", "--detach", paused.id.as_str()]
    );
}

#[tokio::test]
async fn dashboard_changes_follow_the_same_rules_as_the_cli() {
    let (_dir, state) = setup();
    let database = state.database.clone();
    let app = router(state);
    let own = format!("http://127.0.0.1:{PORT}");

    let foreign = app
        .clone()
        .oneshot(change(
            Method::POST,
            "/api/v1/projects/demo/tasks",
            serde_json::json!({ "title": "Sneaky" }),
            Some("http://attacker.example"),
        ))
        .await
        .expect("call");
    assert_eq!(foreign.status(), StatusCode::FORBIDDEN);

    let created = app
        .clone()
        .oneshot(change(
            Method::POST,
            "/api/v1/projects/demo/tasks",
            serde_json::json!({ "title": "Show prices", "priority": "high", "acceptance_criteria": ["Prices use the store currency", " "], "depends_on": ["DEM-1"] }),
            Some(&own),
        ))
        .await
        .expect("call");
    assert_eq!(created.status(), StatusCode::OK);
    let created = json(created).await;
    let key = created["task"]["key"].as_str().expect("key").to_string();
    assert_eq!(created["task"]["priority"], "high");
    assert_eq!(
        created["task"]["acceptance_criteria"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    let edited = app
        .clone()
        .oneshot(change(
            Method::PATCH,
            &format!("/api/v1/projects/demo/tasks/{key}"),
            serde_json::json!({ "title": "Show prices in the store currency" }),
            Some(&own),
        ))
        .await
        .expect("call");
    assert_eq!(
        json(edited).await["task"]["title"],
        "Show prices in the store currency"
    );

    let status = |body: serde_json::Value| {
        let app = app.clone();
        async move {
            app.oneshot(change(
                Method::POST,
                "/api/v1/projects/demo/tasks/DEM-2/status",
                body,
                Some(&format!("http://127.0.0.1:{PORT}")),
            ))
            .await
            .expect("call")
            .status()
        }
    };
    assert_eq!(
        status(serde_json::json!({ "status": "blocked" })).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(serde_json::json!({ "status": "completed" })).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        status(serde_json::json!({ "status": "blocked", "reason": "Waiting for pricing" })).await,
        StatusCode::OK
    );
    assert_eq!(
        status(serde_json::json!({ "status": "pending" })).await,
        StatusCode::OK
    );

    let mut store = Store::open(&database).expect("store");
    let project = store.find_project("demo").expect("project");
    let dependent = store.task_by_key(project.id, "DEM-2").expect("task");
    let expiry = chrono::Utc::now() + chrono::Duration::hours(1);
    assert!(
        store
            .acquire_lease(dependent.id, "run-1", expiry, None)
            .expect("lease")
    );
    assert_eq!(
        status(serde_json::json!({ "status": "cancelled" })).await,
        StatusCode::CONFLICT
    );

    let run = store
        .create_run(&agent_runner_store::NewRun {
            project_id: project.id,
            provider: "codex".into(),
            workflow: "run".into(),
            mode: Default::default(),
            scope: Default::default(),
            budget: agent_runner_core::RunBudget {
                max_iterations: None,
                max_tasks: None,
                max_minutes: None,
                max_consecutive_no_progress: 3,
                session_timeout_minutes: 90,
            },
            allow_provider_fallback: false,
            status: agent_runner_core::RunStatus::Waiting,
        })
        .expect("run");
    let details = json(
        app.clone()
            .oneshot(request(
                Method::GET,
                "/api/v1/projects/demo",
                &format!("127.0.0.1:{PORT}"),
                Some(TOKEN),
            ))
            .await
            .expect("call"),
    )
    .await;
    assert_eq!(details["runs"][0]["id"], run.id.as_str());
    let stopped = app
        .clone()
        .oneshot(change(
            Method::POST,
            &format!("/api/v1/runs/{}/stop", run.id),
            serde_json::json!({}),
            Some(&own),
        ))
        .await
        .expect("call");
    assert_eq!(json(stopped).await["run"]["status"], "stopped");
    let again = app
        .oneshot(change(
            Method::POST,
            &format!("/api/v1/runs/{}/stop", run.id),
            serde_json::json!({}),
            Some(&own),
        ))
        .await
        .expect("call");
    assert_eq!(again.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn instructions_show_what_the_provider_reads_itself() {
    let (_dir, state) = setup();
    {
        let mut store = Store::open(&state.database).expect("store");
        let project = store.find_project("demo").expect("project");
        let root = std::path::PathBuf::from(&project.root_path);
        std::fs::create_dir_all(root.join("web")).expect("mkdir");
        std::fs::write(root.join("AGENTS.md"), "Run the tests.").expect("write");
        std::fs::write(root.join("web/AGENTS.md"), "Run the tests.").expect("write");
        std::fs::write(root.join("CLAUDE.md"), "Claude only.").expect("write");
        agent_runner_engine::registry::refresh_project(&mut store, &project).expect("refresh");
    }
    let app = router(state);
    let host = format!("localhost:{PORT}");
    let body = json(
        app.oneshot(request(
            Method::GET,
            "/api/v1/projects/demo/instructions?provider=antigravity",
            &host,
            Some(TOKEN),
        ))
        .await
        .expect("call"),
    )
    .await;
    assert_eq!(body["provider"], "antigravity", "{body}");
    assert!(body["providers"].as_array().expect("providers").len() >= 3);
    let files = body["report"]["files"].as_array().expect("files");
    let state_of = |path: &str| {
        files
            .iter()
            .find(|file| file["path"] == path)
            .unwrap_or_else(|| panic!("{path} in {body}"))
    };
    assert_eq!(state_of("AGENTS.md")["loading"], "at_start");
    assert_eq!(state_of("CLAUDE.md")["loading"], "not_loaded");
    let nested = state_of("web/AGENTS.md");
    assert_eq!(nested["loading"], "undocumented");
    assert_eq!(nested["same_as"], "AGENTS.md");
    let pointer = body["report"]["prompt_pointer"].as_str().expect("pointer");
    assert!(
        pointer.contains("CLAUDE.md") && !pointer.contains("web/AGENTS.md"),
        "{pointer}"
    );
}

#[tokio::test]
async fn projects_and_milestones_are_managed_like_the_cli() {
    let (dir, state) = setup();
    let app = router(state);
    let send = |method: Method, uri: &str, body: serde_json::Value| {
        app.clone().oneshot(change(method, uri, body, None))
    };

    let elsewhere = dir.path().join("shop");
    std::fs::create_dir_all(&elsewhere).expect("mkdir");
    std::fs::write(elsewhere.join("README.md"), "# Shop").expect("write");
    let before: Vec<_> = std::fs::read_dir(&elsewhere).expect("dir").collect();
    let registered = send(
        Method::POST,
        "/api/v1/projects",
        serde_json::json!({ "path": elsewhere.to_string_lossy(), "name": "Shop" }),
    )
    .await
    .expect("call");
    assert_eq!(registered.status(), StatusCode::OK);
    let registered = json(registered).await;
    assert_eq!(registered["project"]["name"], "Shop");
    assert_eq!(registered["created"], true);
    let after: Vec<_> = std::fs::read_dir(&elsewhere).expect("dir").collect();
    assert_eq!(
        before.len(),
        after.len(),
        "registration writes nothing into the project"
    );
    for (body, status) in [
        (
            serde_json::json!({ "path": "relative/path" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            serde_json::json!({ "path": dir.path().join("missing").to_string_lossy() }),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let response = send(Method::POST, "/api/v1/projects", body.clone())
            .await
            .expect("call");
        assert_eq!(response.status(), status, "{body}");
    }

    let renamed = send(
        Method::PATCH,
        "/api/v1/projects/demo",
        serde_json::json!({ "name": "Demo store", "description": "Checkout and pricing" }),
    )
    .await
    .expect("call");
    assert_eq!(renamed.status(), StatusCode::OK);
    assert_eq!(json(renamed).await["project"]["name"], "Demo store");
    let blank = send(
        Method::PATCH,
        "/api/v1/projects/demo",
        serde_json::json!({ "name": " " }),
    )
    .await
    .expect("call");
    assert_eq!(blank.status(), StatusCode::BAD_REQUEST);

    let created = send(
        Method::POST,
        "/api/v1/projects/demo/milestones",
        serde_json::json!({ "title": "Pricing", "key": "p1" }),
    )
    .await
    .expect("call");
    assert_eq!(created.status(), StatusCode::OK);
    assert_eq!(json(created).await["milestone"]["key"], "P1");
    for (body, status) in [
        (
            serde_json::json!({ "title": "Again", "key": "P1" }),
            StatusCode::CONFLICT,
        ),
        (
            serde_json::json!({ "title": "Bad", "key": "P 2" }),
            StatusCode::BAD_REQUEST,
        ),
        (serde_json::json!({ "title": " " }), StatusCode::BAD_REQUEST),
    ] {
        let response = send(
            Method::POST,
            "/api/v1/projects/demo/milestones",
            body.clone(),
        )
        .await
        .expect("call");
        assert_eq!(response.status(), status, "{body}");
    }
    let edited = send(
        Method::PATCH,
        "/api/v1/projects/demo/milestones/p1",
        serde_json::json!({ "title": "Pricing and tax", "description": "" }),
    )
    .await
    .expect("call");
    assert_eq!(edited.status(), StatusCode::OK);
    let edited = json(edited).await;
    assert_eq!(edited["milestone"]["title"], "Pricing and tax");
    assert!(edited["milestone"]["description"].is_null());
}

#[tokio::test]
async fn projects_are_archived_restored_and_removed_with_confirmation() {
    let (dir, state) = setup();
    let app = router(state);
    let post = |uri: &str, body: serde_json::Value| {
        app.clone().oneshot(change(Method::POST, uri, body, None))
    };
    let host = format!("localhost:{PORT}");
    let overview = || async {
        json(
            app.clone()
                .oneshot(request(Method::GET, "/api/v1/overview", &host, Some(TOKEN)))
                .await
                .expect("call"),
        )
        .await
    };

    let archived = post("/api/v1/projects/demo/archive", serde_json::json!({}))
        .await
        .expect("call");
    assert_eq!(archived.status(), StatusCode::OK);
    let listed = overview().await;
    assert_eq!(listed["projects"].as_array().map(Vec::len), Some(0));
    assert_eq!(listed["archived"][0]["slug"], "demo");

    let restored = post("/api/v1/projects/demo/restore", serde_json::json!({}))
        .await
        .expect("call");
    assert_eq!(restored.status(), StatusCode::OK);
    assert_eq!(overview().await["projects"][0]["slug"], "demo");
    let again = post("/api/v1/projects/demo/restore", serde_json::json!({}))
        .await
        .expect("call");
    assert_eq!(again.status(), StatusCode::BAD_REQUEST);

    let unconfirmed = post(
        "/api/v1/projects/demo/remove",
        serde_json::json!({ "confirm": "dem" }),
    )
    .await
    .expect("call");
    assert_eq!(unconfirmed.status(), StatusCode::BAD_REQUEST);
    let removed = post(
        "/api/v1/projects/demo/remove",
        serde_json::json!({ "confirm": "demo" }),
    )
    .await
    .expect("call");
    assert_eq!(removed.status(), StatusCode::OK);
    assert_eq!(
        overview().await["projects"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(dir.path().join("project/README.md").exists(), "files stay");
}
