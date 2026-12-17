//! Loopback action route. The session API token is rejected on purpose.

use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use tauri::{AppHandle, Emitter, Manager};

use super::automation;
use super::driver::WebViewDriver;
use super::types::ActionRequest;

const MAX_BODY: usize = 16 * 1024;

pub fn handle(app: AppHandle, session_token: &str, headers: &HeaderMap, body: &[u8]) -> Response {
    if let Some(status) = admission(headers, body.len(), session_token, &expected_hosts()) {
        let code = if status == StatusCode::UNAUTHORIZED {
            "NOT_BOUND"
        } else {
            "ACTION_DENIED"
        };
        return rejected(status, code);
    }
    let Ok(bearer) = std::str::from_utf8(bearer_bytes(headers)) else {
        return rejected(StatusCode::UNAUTHORIZED, "NOT_BOUND");
    };
    if !automation().token_known(bearer.trim()) {
        return rejected(StatusCode::UNAUTHORIZED, "NOT_BOUND");
    }
    // Parked agents keep a process. Never let a background chat keep using
    // a foreground tab or recover its old grant after being promoted.
    let owner = automation().connection_session(bearer.trim());
    let mgr = app.state::<std::sync::Arc<crate::session_manager::SessionManager>>();
    if let Some(owner) = owner {
        if mgr.current_context_ids().1.as_deref() != Some(owner.as_str())
            || !crate::store::load_settings().browser_automation_enabled
        {
            automation().release_page(&owner);
            return rejected(StatusCode::FORBIDDEN, "NOT_BOUND");
        }
    }
    let request: ActionRequest = match serde_json::from_slice(body) {
        Ok(request) => request,
        Err(_) => return rejected(StatusCode::BAD_REQUEST, "ACTION_DENIED"),
    };
    let driver = WebViewDriver::new(app.clone());
    let app_emit = app.clone();
    let result = automation().execute(bearer.trim(), request, &driver, &mut |outgoing| {
        let _ = app_emit.emit_to(
            outgoing.window_label.as_str(),
            "browser-automation:event",
            &outgoing.event,
        );
    });
    (StatusCode::OK, Json(result)).into_response()
}

pub fn admission(
    headers: &HeaderMap,
    len: usize,
    session_token: &str,
    hosts: &[String],
) -> Option<StatusCode> {
    if len > MAX_BODY {
        return Some(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if headers.contains_key(header::ORIGIN) {
        return Some(StatusCode::FORBIDDEN);
    }
    let Ok(bearer) = std::str::from_utf8(bearer_bytes(headers)) else {
        return Some(StatusCode::UNAUTHORIZED);
    };
    let bearer = bearer.trim();
    if bearer.is_empty() || constant_time_eq(bearer, session_token) {
        return Some(StatusCode::UNAUTHORIZED);
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .trim();
    if hosts.is_empty() || !hosts.iter().any(|item| item.eq_ignore_ascii_case(host)) {
        return Some(StatusCode::FORBIDDEN);
    }
    None
}

pub fn expected_hosts() -> Vec<String> {
    let Some(endpoint) = crate::session_api::read_endpoint_file() else {
        return Vec::new();
    };
    let Ok(url) = url::Url::parse(&endpoint.url) else {
        return Vec::new();
    };
    let Some(port) = url.port() else {
        return Vec::new();
    };
    vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")]
}

pub(crate) fn bearer_bytes(headers: &HeaderMap) -> &[u8] {
    headers
        .get(header::AUTHORIZATION)
        .map(|value| value.as_bytes())
        .and_then(|value| value.strip_prefix(b"Bearer "))
        .unwrap_or(b"")
}

fn constant_time_eq(left: &str, right: &str) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.bytes()
        .zip(right.bytes())
        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
        == 0
}

fn rejected(status: StatusCode, code: &str) -> Response {
    (
        status,
        Json(serde_json::json!({
            "status": "error",
            "code": code,
            "retry": false,
            "safeMessage": "The browser action was rejected.",
            "nextStep": "stop",
        })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_token_origin_and_foreign_host_are_rejected() {
        let hosts = vec!["127.0.0.1:9".to_string()];
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, "127.0.0.1:9".parse().unwrap());
        headers.insert(
            header::AUTHORIZATION,
            "Bearer session-token".parse().unwrap(),
        );
        assert_eq!(
            admission(&headers, 20, "session-token", &hosts),
            Some(StatusCode::UNAUTHORIZED)
        );

        headers.insert(header::ORIGIN, "http://localhost:5173".parse().unwrap());
        headers.insert(
            header::AUTHORIZATION,
            "Bearer browser-token".parse().unwrap(),
        );
        assert_eq!(
            admission(&headers, 20, "session-token", &hosts),
            Some(StatusCode::FORBIDDEN)
        );

        headers.remove(header::ORIGIN);
        headers.insert(header::HOST, "evil.test".parse().unwrap());
        assert_eq!(
            admission(&headers, 20, "session-token", &hosts),
            Some(StatusCode::FORBIDDEN)
        );

        headers.insert(header::HOST, "127.0.0.1:9".parse().unwrap());
        assert_eq!(admission(&headers, 20, "session-token", &hosts), None);
        assert_eq!(
            admission(&headers, 20_000, "session-token", &hosts),
            Some(StatusCode::PAYLOAD_TOO_LARGE)
        );
    }
}
