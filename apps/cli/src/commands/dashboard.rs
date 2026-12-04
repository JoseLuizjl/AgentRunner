use std::sync::Arc;
use std::time::Duration;

use agent_runner_process::{ProcessSpec, find_executable, run as run_process};
use agent_runner_server::{CliLauncher, LaunchFailure};
use serde_json::{Value, json};

use crate::app::App;
use crate::error::{CliError, CliResult};

fn open_browser(url: &str) -> bool {
    let (program, args): (&str, Vec<String>) = if cfg!(windows) {
        ("explorer", vec![url.to_string()])
    } else if cfg!(target_os = "macos") {
        ("open", vec![url.to_string()])
    } else {
        ("xdg-open", vec![url.to_string()])
    };
    find_executable(program)
        .map(|path| {
            run_process(
                &ProcessSpec::new(path)
                    .args(args)
                    .timeout(std::time::Duration::from_secs(10)),
            )
            .is_ok()
        })
        .unwrap_or(false)
}

/// Runs this executable with `--json`. `start --detach` and `resume --detach` hand the run to a
/// background worker and return within seconds, so the request doesn't wait for the run.
fn cli_launcher() -> CliResult<CliLauncher> {
    let program = std::env::current_exe()?;
    Ok(Arc::new(move |args: &[String]| {
        let failure = |kind: &str, message: String| LaunchFailure {
            kind: kind.to_string(),
            message,
        };
        let output = run_process(
            &ProcessSpec::new(&program)
                .args(std::iter::once("--json".to_string()).chain(args.iter().cloned()))
                .timeout(Duration::from_secs(60)),
        )
        .map_err(|error| failure("failure", error.to_string()))?;
        if output.success() {
            return serde_json::from_str(&output.stdout)
                .map_err(|_| failure("failure", "the command printed no JSON result".into()));
        }
        let error = serde_json::from_str::<Value>(&output.stderr)
            .ok()
            .and_then(|value| value.get("error").cloned());
        let text = |key: &str| {
            error
                .as_ref()
                .and_then(|e| e.get(key))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        let message = match (text("message"), text("hint")) {
            (Some(message), Some(hint)) => format!("{message}. {hint}"),
            (Some(message), None) => message,
            _ => output.stderr.trim().to_string(),
        };
        Err(failure(
            &text("kind").unwrap_or_else(|| "failure".into()),
            message,
        ))
    }))
}

pub fn run(app: &mut App, port: Option<u16>, no_open: bool) -> CliResult {
    app.store()?;
    let port = port.unwrap_or(app.config.dashboard.port);
    if app.config.dashboard.host != "127.0.0.1" && app.config.dashboard.host != "localhost" {
        return Err(CliError::invalid(
            "the dashboard only binds to the loopback interface; set dashboard.host to 127.0.0.1",
        ));
    }
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let paths = app.paths.clone();
    let out = app.out;
    let launcher = cli_launcher()?;
    runtime.block_on(async move {
        let bound = agent_runner_server::bind(port).await.map_err(|error| CliError::unavailable(error.to_string()))?;
        let url = bound.url();
        let address = bound.address;
        out.emit(&json!({ "url": url, "address": address.to_string(), "assets": agent_runner_server::assets_available() }), |style| {
            let mut text = format!("{} {url}", style.bold("Dashboard"));
            if address.port() != port {
                text.push_str(&style.dim(&format!("\nport {port} was busy; using {}", address.port())));
            }
            if !agent_runner_server::assets_available() {
                text.push_str(&format!("\n{}", style.yellow("Dashboard assets are not built into this binary; only the JSON API is served.")));
            }
            text.push_str(&style.dim("\nRuns keep going after you close the browser. Ctrl+C stops the server."));
            text
        });
        if !no_open {
            open_browser(&url);
        }
        agent_runner_server::serve(bound, paths, Some(launcher)).await.map_err(|error| CliError::failure(error.to_string()))
    })
}
