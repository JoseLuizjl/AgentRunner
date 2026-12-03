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
    assert_eq!(write.status(), StatusCode::METHOD_NOT_ALLOWED);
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
