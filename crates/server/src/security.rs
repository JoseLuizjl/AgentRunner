use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::ServerState;

const COOKIE: &str = "agent_runner_session";
const WRITE_HEADER: &str = "x-agent-runner-request";

fn allowed_host(headers: &HeaderMap, port: u16) -> bool {
    let Some(host) = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
    else {
        return false;
    };
    [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
    ]
    .iter()
    .any(|allowed| allowed.eq_ignore_ascii_case(host))
}

/// Writes need a header a cross-site page can't send without a CORS preflight, which this server
/// never answers, and an Origin (when the browser sends one) that is this server.
fn write_allowed(headers: &HeaderMap) -> bool {
    let marked = headers
        .get(WRITE_HEADER)
        .and_then(|value| value.to_str().ok())
        == Some("1");
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let same_origin = headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .is_none_or(|origin| origin.eq_ignore_ascii_case(&format!("http://{host}")));
    let same_site = headers
        .get("sec-fetch-site")
        .and_then(|value| value.to_str().ok())
        .is_none_or(|site| site == "same-origin");
    marked && same_origin && same_site
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    left.len() == right.len()
        && left
            .bytes()
            .zip(right.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

fn presented_token(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        && let Some(token) = value.strip_prefix("Bearer ")
    {
        return Some(token.trim().to_string());
    }
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(name, _)| *name == COOKIE)
        .map(|(_, value)| value.to_string())
}

fn redirect_target(path: &str) -> &str {
    if path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') {
        path
    } else {
        "/"
    }
}

fn harden(mut response: Response) -> Response {
    let headers = response.headers_mut();
    let set = |headers: &mut HeaderMap, name: header::HeaderName, value: &'static str| {
        headers.insert(name, HeaderValue::from_static(value));
    };
    set(
        headers,
        header::CONTENT_SECURITY_POLICY,
        "default-src 'self'; img-src 'self' data:; style-src 'self'; font-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
    );
    set(headers, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(headers, header::REFERRER_POLICY, "no-referrer");
    set(headers, header::X_FRAME_OPTIONS, "DENY");
    headers.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    headers.insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}

pub async fn guard(
    State(state): State<ServerState>,
    request: Request<Body>,
    next: Next,
) -> Response {
    if !allowed_host(request.headers(), state.port) {
        return harden((StatusCode::MISDIRECTED_REQUEST, "unexpected Host header").into_response());
    }
    let reading = request.method() == Method::GET || request.method() == Method::HEAD;
    if !reading {
        if !request.uri().path().starts_with("/api/") {
            return harden(
                (
                    StatusCode::METHOD_NOT_ALLOWED,
                    "only the API accepts changes",
                )
                    .into_response(),
            );
        }
        if !write_allowed(request.headers()) {
            return harden(
                (
                    StatusCode::FORBIDDEN,
                    axum::Json(serde_json::json!({ "error": "changes must come from the dashboard page itself" })),
                )
                    .into_response(),
            );
        }
    }
    let query_token = request
        .uri()
        .query()
        .and_then(|query| {
            query
                .split('&')
                .find_map(|pair| pair.strip_prefix("token="))
        })
        .map(str::to_string);
    if let Some(token) = query_token {
        if !constant_time_eq(&token, &state.token) {
            return harden(
                (
                    StatusCode::UNAUTHORIZED,
                    "invalid or expired dashboard link; run `agent-runner dashboard` again",
                )
                    .into_response(),
            );
        }
        let cookie = format!(
            "{COOKIE}={}; HttpOnly; SameSite=Strict; Path=/",
            state.token
        );
        let response = Response::builder()
            .status(StatusCode::SEE_OTHER)
            .header(header::LOCATION, redirect_target(request.uri().path()))
            .header(header::SET_COOKIE, cookie)
            .body(Body::empty())
            .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
        return harden(response);
    }
    if request.uri().path().starts_with("/api/") {
        let authorized = presented_token(request.headers())
            .is_some_and(|token| constant_time_eq(&token, &state.token));
        if !authorized {
            return harden((StatusCode::UNAUTHORIZED, axum::Json(serde_json::json!({ "error": "open the dashboard through the link printed by `agent-runner dashboard`" }))).into_response());
        }
    }
    harden(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_hosts_on_the_bound_port_are_accepted() {
        let mut headers = HeaderMap::new();
        for (host, ok) in [
            ("127.0.0.1:43871", true),
            ("localhost:43871", true),
            ("evil.example:43871", false),
            ("127.0.0.1:80", false),
        ] {
            headers.insert(header::HOST, HeaderValue::from_str(host).expect("host"));
            assert_eq!(allowed_host(&headers, 43871), ok, "{host}");
        }
        headers.remove(header::HOST);
        assert!(!allowed_host(&headers, 43871));
    }

    #[test]
    fn token_redirects_stay_on_this_origin() {
        assert_eq!(redirect_target("/projects/app"), "/projects/app");
        assert_eq!(redirect_target("//evil.example/x"), "/");
        assert_eq!(redirect_target("/\\evil.example"), "/");
    }

    #[test]
    fn reads_tokens_from_cookies_or_bearer() {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::COOKIE,
            HeaderValue::from_static("theme=dark; agent_runner_session=abc"),
        );
        assert_eq!(presented_token(&headers).as_deref(), Some("abc"));
        headers.insert(
            header::AUTHORIZATION,
            HeaderValue::from_static("Bearer xyz"),
        );
        assert_eq!(presented_token(&headers).as_deref(), Some("xyz"));
        assert!(constant_time_eq("abc", "abc"));
        assert!(!constant_time_eq("abc", "abd"));
        assert!(!constant_time_eq("abc", "ab"));
    }
}
