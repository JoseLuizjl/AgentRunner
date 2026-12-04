mod actions;
mod api;
mod security;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use agent_runner_config::AppPaths;
use axum::Router;
use axum::body::Body;
use axum::http::{StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rust_embed::RustEmbed;
use thiserror::Error;

#[derive(RustEmbed)]
#[folder = "../../apps/dashboard/dist"]
#[allow_missing = true]
struct Assets;

#[derive(Debug, Error)]
pub enum ServerError {
    #[error("no free port found between {first} and {last}")]
    NoFreePort { first: u16, last: u16 },
    #[error("server error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Clone)]
pub struct ServerState {
    pub database: PathBuf,
    pub paths: AppPaths,
    pub token: Arc<String>,
    pub port: u16,
    /// Starts and resumes runs; without one, those requests answer that they aren't available.
    pub launcher: Option<CliLauncher>,
}

/// Runs an `agent-runner` command (arguments after the program name) with JSON output and
/// returns what it printed, so the dashboard starts runs exactly as the CLI does.
pub type CliLauncher =
    Arc<dyn Fn(&[String]) -> Result<serde_json::Value, LaunchFailure> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct LaunchFailure {
    /// The CLI's error kind, such as `not_found`, `invalid` or `unavailable`.
    pub kind: String,
    pub message: String,
}

pub struct Bound {
    listener: tokio::net::TcpListener,
    pub address: SocketAddr,
    pub token: String,
}

impl Bound {
    pub fn url(&self) -> String {
        format!("http://{}/?token={}", self.address, self.token)
    }
}

pub async fn bind(preferred_port: u16) -> Result<Bound, ServerError> {
    let host = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let last = preferred_port.saturating_add(20);
    for port in preferred_port..=last {
        if let Ok(listener) = tokio::net::TcpListener::bind(SocketAddr::new(host, port)).await {
            let address = listener.local_addr()?;
            return Ok(Bound {
                listener,
                address,
                token: uuid::Uuid::new_v4().simple().to_string(),
            });
        }
    }
    Err(ServerError::NoFreePort {
        first: preferred_port,
        last,
    })
}

pub fn router(state: ServerState) -> Router {
    Router::new()
        .nest("/api/v1", api::routes())
        .fallback(get(static_asset))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            security::guard,
        ))
        .with_state(state)
}

pub async fn serve(
    bound: Bound,
    paths: AppPaths,
    launcher: Option<CliLauncher>,
) -> Result<(), ServerError> {
    let state = ServerState {
        database: paths.database(),
        paths,
        token: Arc::new(bound.token.clone()),
        port: bound.address.port(),
        launcher,
    };
    axum::serve(bound.listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}

pub fn assets_available() -> bool {
    Assets::get("index.html").is_some()
}

async fn static_asset(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let candidate = if path.is_empty() { "index.html" } else { path };
    let asset = Assets::get(candidate).or_else(|| {
        (!candidate.contains('.'))
            .then(|| Assets::get("index.html"))
            .flatten()
    });
    match asset {
        Some(file) => {
            let cache = if candidate.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
            Response::builder()
                .header(header::CONTENT_TYPE, file.metadata.mimetype())
                .header(header::CACHE_CONTROL, cache)
                .body(Body::from(file.data.into_owned()))
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        None if candidate == "index.html" => (
            StatusCode::SERVICE_UNAVAILABLE,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            "The dashboard assets are not part of this build. Build them with `npm ci && npm run build` in apps/dashboard and rebuild agent-runner. The JSON API under /api/v1 is available.",
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}
