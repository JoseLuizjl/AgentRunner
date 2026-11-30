use agent_runner_process::{ProcessSpec, find_executable, run as run_process};
use serde_json::json;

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
            text.push_str(&style.dim("\nRead-only view of local data. Runs keep going after you close the browser. Ctrl+C stops the server."));
            text
        });
        if !no_open {
            open_browser(&url);
        }
        agent_runner_server::serve(bound, paths).await.map_err(|error| CliError::failure(error.to_string()))
    })
}
