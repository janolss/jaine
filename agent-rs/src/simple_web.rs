use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{auth_ok, chat, config, mcp};

struct SimpleState {
    config: config::Config,
    login: Mutex<Login>,
}

#[derive(Clone)]
enum Login {
    NotStarted,
    Pending,
    Ready,
    Failed(String),
}

pub(crate) fn router(config: config::Config) -> Router {
    let state = Arc::new(SimpleState {
        config,
        login: Mutex::new(Login::NotStarted),
    });
    Router::new()
        .route("/simple/", get(index))
        .route("/simple/app.js", get(script))
        .route("/simple/style.css", get(style))
        .route("/simple/login", post(login).get(login_status))
        .route("/simple/models", get(models))
        .route("/simple/connect", post(connect))
        .route("/simple/repositories", get(repositories))
        .with_state(state)
}

fn authorized(headers: &HeaderMap, state: &SimpleState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    )
}

fn asset(
    headers: &HeaderMap,
    state: &SimpleState,
    kind: &'static str,
    body: &'static str,
) -> Response {
    let expected = format!("127.0.0.1:{}", state.config.port);
    if headers.get(header::HOST).and_then(|h| h.to_str().ok()) != Some(expected.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    ).into_response()
}

async fn index(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/html; charset=utf-8",
        include_str!("../web/simple.html"),
    )
}

async fn script(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        include_str!("../web/simple.js"),
    )
}

async fn style(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/css; charset=utf-8",
        include_str!("../web/simple.css"),
    )
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn login(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    {
        let mut login = state.login.lock().expect("login lock poisoned");
        if matches!(*login, Login::Pending) {
            return reply(
                StatusCode::CONFLICT,
                json!({"error":"Inloggning pågår redan"}),
            );
        }
        *login = Login::Pending;
    }
    let background = state.clone();
    tokio::spawn(async move {
        let result = match &background.config.copilot {
            Some(copilot) => copilot.browser_login().await,
            None => Err("Copilot är inte tillgänglig".into()),
        };
        *background.login.lock().expect("login lock poisoned") = match result {
            Ok(()) => Login::Ready,
            Err(error) => Login::Failed(error),
        };
    });
    reply(StatusCode::ACCEPTED, json!({"status":"pending"}))
}

async fn login_status(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let status = match &*state.login.lock().expect("login lock poisoned") {
        Login::NotStarted => json!({"status":"not_started"}),
        Login::Pending => json!({"status":"pending"}),
        Login::Ready => json!({"status":"ready"}),
        Login::Failed(error) => json!({"status":"failed","error":error}),
    };
    reply(StatusCode::OK, status)
}

async fn models(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if !matches!(
        *state.login.lock().expect("login lock poisoned"),
        Login::Ready
    ) {
        return reply(
            StatusCode::CONFLICT,
            json!({"error":"Logga in på GitHub först"}),
        );
    }
    let Some(copilot) = &state.config.copilot else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Copilot är inte tillgänglig"}),
        );
    };
    match copilot.browser_models().await {
        Ok(models) => reply(StatusCode::OK, json!({"models":models})),
        Err(error) => reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error":error})),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Connect {
    base_url: String,
    api_key: String,
    allow_writes: bool,
}

async fn connect(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<Connect>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if !config::safe_web_key_backend(&request.base_url)
        || request.api_key.is_empty()
        || request.api_key.len() > 4096
        || !request
            .api_key
            .bytes()
            .all(|byte| (0x21..=0x7e).contains(&byte))
    {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Kontrollera 2c8-adressen och API-nyckeln"}),
        );
    }
    let (Some(manager), Some(command)) =
        (&state.config.modelm8_process, &state.config.modelm8_command)
    else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"modelM8 saknas"}),
        );
    };
    match manager
        .start_with_web_settings(
            command,
            state.config.mcp_timeout_ms,
            request.api_key,
            Some((request.base_url, request.allow_writes)),
        )
        .await
    {
        Ok(()) => reply(StatusCode::ACCEPTED, json!({"status":"starting"})),
        Err(()) => reply(
            StatusCode::CONFLICT,
            json!({"error":"modelM8 är redan startad eller kunde inte startas; starta om JAIne"}),
        ),
    }
}

async fn repositories(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }

    let result = mcp::call_modelm8_tool(
        &state.config,
        "list_repositories",
        json!({"maxResults":"200","projection":"SIMPLE"}),
    )
    .await;
    match result {
        Ok(result) => {
            let mut rows = result
                .structured
                .as_ref()
                .map(chat::extract_rows)
                .unwrap_or_default();
            if rows.is_empty() {
                rows = chat::extract_rows(&Value::String(result.text));
            }

            let repositories: Vec<_> = rows
                .into_iter()
                .filter_map(|row| {
                    let id = row.get("uuid").or_else(|| row.get("id"))?.as_str()?;
                    let id = uuid::Uuid::parse_str(id).ok()?.to_string();
                    let name = row.get("name")?.as_str()?.to_owned();
                    Some(json!({"id":id,"name":name}))
                })
                .collect();
            reply(StatusCode::OK, json!({"repositories":repositories}))
        }
        Err(error) => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":format!("Kunde inte hämta repon från 2c8: {error}")}),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::post;

    async fn mock_mcp(Json(body): Json<Value>) -> Response {
        let result = match body["method"].as_str().unwrap_or_default() {
            "notifications/initialized" => return StatusCode::ACCEPTED.into_response(),
            "initialize" => json!({
                "protocolVersion":"2025-11-25",
                "capabilities":{"tools":{}},
                "serverInfo":{"name":"synthetic","version":"1"}
            }),
            "tools/call" => json!({"content":[{"type":"text","text":
                r#"[{"uuid":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa","name":"Testrepo"}]"#
            }]}),
            _ => json!({}),
        };
        Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result})).into_response()
    }

    #[tokio::test]
    async fn repository_picker_reads_names_from_modelm8() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, Router::new().route("/mcp", post(mock_mcp)))
                .await
                .unwrap()
        });
        let config = config::Config {
            port: 8787,
            agent_token: "test-token".into(),
            cors_origin: None,
            modelm8_url: format!("http://{address}/mcp"),
            modelm8_command: None,
            modelm8_process: None,
            mcp_timeout_ms: 5000,
            ollama_base_url: "http://127.0.0.1:1".into(),
            ollama_model: "test".into(),
            ollama_timeout_ms: 100,
            use_llm: true,
            max_tool_rounds: 1,
            source_grounded: true,
            copilot: None,
        };
        let state = Arc::new(SimpleState {
            config,
            login: Mutex::new(Login::NotStarted),
        });
        assert_eq!(
            models(State(state.clone()), HeaderMap::new())
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            repositories(State(state.clone()), HeaderMap::new())
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        assert_eq!(
            models(State(state.clone()), headers.clone()).await.status(),
            StatusCode::CONFLICT
        );
        let response = repositories(State(state), headers).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        let body: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body["repositories"],
            json!([{
                "id":"aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa", "name":"Testrepo"
            }])
        );
        server.abort();
    }
}
