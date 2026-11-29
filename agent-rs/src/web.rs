use std::sync::Arc;

use axum::{
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header, uri::Authority},
    response::{IntoResponse, Response},
};

use crate::AppState;

const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

fn local_host(headers: &HeaderMap) -> bool {
    let mut hosts = headers.get_all(header::HOST).iter();
    let Some(host) = hosts.next() else {
        return false;
    };
    if hosts.next().is_some() {
        return false;
    }
    host.to_str()
        .ok()
        .and_then(|value| value.parse::<Authority>().ok())
        .is_some_and(|authority| authority.host() == "127.0.0.1" && authority.port_u16().is_some())
}

fn response(
    headers: &HeaderMap,
    state: &AppState,
    content_type: &'static str,
    body: &'static str,
) -> Response {
    let mut response = if !local_host(headers) {
        (StatusCode::FORBIDDEN, "Open JAIne using 127.0.0.1.").into_response()
    } else if state.config.agent_token == "dev-change-me" {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            "Configure a unique secret agent token before opening the web UI.",
        )
            .into_response()
    } else {
        ([(header::CONTENT_TYPE, content_type)], body).into_response()
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
}

pub async fn index(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    response(
        &headers,
        &state,
        "text/html; charset=utf-8",
        include_str!("../web/index.html"),
    )
}

pub async fn script(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    response(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        include_str!("../web/app.js"),
    )
}

pub async fn style(State(state): State<Arc<AppState>>, headers: HeaderMap) -> Response {
    response(
        &headers,
        &state,
        "text/css; charset=utf-8",
        include_str!("../web/style.css"),
    )
}
