use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{auth_ok, chat, config, mcp, provider, sessions};

/// The model last used with each provider. It is kept by the agent, because the
/// web port, and with it the browser's own storage, changes between starts.
const CHOICES_FILE: &str = "web-model-choice.json";
#[cfg(unix)]
const MAX_CHOICES_BYTES: u64 = 16 * 1024;

type Choices = BTreeMap<String, String>;

struct SimpleState {
    config: config::Config,
    login: Mutex<Login>,
    /// None without a data directory. Locked while the file is read or written.
    choices: Mutex<Option<PathBuf>>,
}

#[derive(Clone)]
enum Login {
    NotStarted,
    Pending,
    Ready,
    Failed(String),
}

struct ProviderState {
    config: config::Config,
    logins: Mutex<HashMap<String, Login>>,
}

pub(crate) fn provider_router(config: config::Config) -> Router {
    let state = Arc::new(ProviderState {
        config,
        logins: Mutex::new(HashMap::new()),
    });
    Router::new()
        .route(
            "/v1/providers/{id}/login",
            post(provider_login).get(provider_login_status),
        )
        .route(
            "/v1/providers/{id}/models",
            get(provider_models).post(provider_models),
        )
        .with_state(state)
}

fn provider_authorized(headers: &HeaderMap, state: &ProviderState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok()),
        &state.config.agent_token,
    )
}

async fn provider_login(
    State(state): State<Arc<ProviderState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !provider_authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Some(provider) = provider::registered_provider(&id) else {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    };
    if !provider.enabled(&state.config) || !provider.requires_login(&state.config) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Inloggning är inte tillgänglig för denna provider"}),
        );
    }
    {
        let mut logins = state.logins.lock().expect("login lock poisoned");
        if matches!(logins.get(&id), Some(Login::Pending)) {
            return reply(
                StatusCode::CONFLICT,
                json!({"error":"Inloggning pågår redan"}),
            );
        }
        logins.insert(id.clone(), Login::Pending);
    }
    let background = state.clone();
    tokio::spawn(async move {
        let status = match provider.login(&background.config).await {
            Ok(()) => Login::Ready,
            Err(_) => Login::Failed("Inloggningen misslyckades eller är inte tillgänglig".into()),
        };
        background
            .logins
            .lock()
            .expect("login lock poisoned")
            .insert(id, status);
    });
    reply(StatusCode::ACCEPTED, json!({"status":"pending"}))
}

async fn provider_login_status(
    State(state): State<Arc<ProviderState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !provider_authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if provider::registered_provider(&id).is_none() {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    }
    let logins = state.logins.lock().expect("login lock poisoned");
    let status = match logins.get(&id) {
        None | Some(Login::NotStarted) => json!({"status":"not_started"}),
        Some(Login::Pending) => json!({"status":"pending"}),
        Some(Login::Ready) => json!({"status":"ready"}),
        Some(Login::Failed(error)) => json!({"status":"failed","error":error}),
    };
    reply(StatusCode::OK, status)
}

async fn provider_models(
    State(state): State<Arc<ProviderState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !provider_authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let credential = match crate::browser_pat(&headers, &state.config) {
        Ok(credential) => credential,
        Err(()) => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"error":"Ogiltig autentisering"}),
            );
        }
    };
    let Some(provider) = provider::registered_provider(&id) else {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    };
    let models = if credential.is_some() {
        provider.session_models(&state.config, credential).await
    } else {
        provider.models(&state.config).await
    };
    match models {
        Ok(models) => reply(StatusCode::OK, json!({"models":models})),
        Err(_) => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Kunde inte hämta providerns modeller; kontrollera anslutning och inloggning"}),
        ),
    }
}

pub(crate) fn router(config: config::Config, data: Option<PathBuf>) -> Router {
    let state = Arc::new(SimpleState {
        config,
        login: Mutex::new(Login::NotStarted),
        choices: Mutex::new(data.map(|data| data.join(CHOICES_FILE))),
    });
    Router::new()
        .route("/simple/", get(index))
        .route("/simple/app.js", get(script))
        .route("/simple/style.css", get(style))
        .route("/simple/login", post(login).get(login_status))
        .route("/simple/models", get(models))
        .route(
            "/simple/model-choice",
            get(model_choice).post(save_model_choice),
        )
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

/// A missing, unreadable or damaged file means that nothing was chosen.
#[cfg(unix)]
fn read_choices(path: &std::path::Path) -> Choices {
    use std::io::Read;
    let Ok(file) = crate::session_disk::open_private(path, false) else {
        return Choices::new();
    };
    let mut text = String::new();
    match file.take(MAX_CHOICES_BYTES).read_to_string(&mut text) {
        Ok(_) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => Choices::new(),
    }
}

/// Replaces the whole file, so an interrupted write leaves the earlier choices.
#[cfg(unix)]
fn write_choices(path: &std::path::Path, choices: &Choices) -> Result<(), String> {
    use std::io::Write;
    let text = serde_json::to_vec(choices).map_err(|error| error.to_string())?;
    let new = path.with_extension(format!("{}.new", uuid::Uuid::new_v4()));
    let written = crate::session_disk::open_private(&new, true).and_then(|mut file| {
        file.write_all(&text)
            .and_then(|()| file.sync_all())
            .and_then(|()| std::fs::rename(&new, path))
            .map_err(|error| error.to_string())
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    written
}

#[cfg(not(unix))]
fn read_choices(_: &std::path::Path) -> Choices {
    Choices::new()
}

#[cfg(not(unix))]
fn write_choices(_: &std::path::Path, _: &Choices) -> Result<(), String> {
    Err("not supported on this platform".into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChoiceQuery {
    provider: String,
}

async fn model_choice(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Query(query): Query<ChoiceQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let path = state.choices.lock().expect("model choice lock poisoned");
    let model = path
        .as_deref()
        .and_then(|path| read_choices(path).remove(&query.provider));
    reply(StatusCode::OK, json!({"model":model}))
}

async fn save_model_choice(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(choice): Json<sessions::ModelSelection>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let key = state
        .config
        .modelm8_process
        .as_ref()
        .and_then(|manager| manager.web_key());
    // A credential sent as a model name must never reach the file.
    if choice.validate().is_err()
        || chat::contains_secret(&choice.model, &state.config, key.as_deref())
    {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Ogiltigt modellval"}),
        );
    }
    let path = state.choices.lock().expect("model choice lock poisoned");
    let saved = path.as_deref().is_some_and(|path| {
        let mut choices = read_choices(path);
        choices.insert(choice.provider, choice.model);
        write_choices(path, &choices)
            .inspect_err(|error| {
                tracing::warn!(%error, path = %path.display(), "could not save the model choice")
            })
            .is_ok()
    });
    if saved {
        reply(StatusCode::OK, json!({"status":"saved"}))
    } else {
        reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Modellvalet kunde inte sparas"}),
        )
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
            let writes_allowed = state
                .config
                .modelm8_process
                .as_ref()
                .and_then(|manager| manager.web_test_writes());
            reply(
                StatusCode::OK,
                json!({"repositories":repositories,"writesAllowed":writes_allowed}),
            )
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

    #[cfg(unix)]
    #[tokio::test]
    async fn model_choice_is_kept_per_provider_between_starts() {
        use std::os::unix::fs::PermissionsExt;
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("model-choice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join(CHOICES_FILE);
        let start = |path: Option<PathBuf>| {
            Arc::new(SimpleState {
                config: test_config(String::new()),
                login: Mutex::new(Login::NotStarted),
                choices: Mutex::new(path),
            })
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let save = |state: Arc<SimpleState>, headers: HeaderMap, provider: &str, model: &str| {
            let choice = sessions::ModelSelection {
                provider: provider.into(),
                model: model.into(),
            };
            async move {
                save_model_choice(State(state), headers, Json(choice))
                    .await
                    .status()
            }
        };
        async fn chosen(state: Arc<SimpleState>, headers: HeaderMap, provider: &str) -> Value {
            let query = ChoiceQuery {
                provider: provider.into(),
            };
            let response = model_choice(State(state), headers, Query(query)).await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            serde_json::from_slice::<Value>(&body).unwrap()["model"].clone()
        }

        let state = start(Some(file.clone()));
        assert_eq!(
            chosen(state.clone(), headers.clone(), "ollama").await,
            Value::Null
        );
        for (provider, model) in [
            ("ollama", "a-long-first-model-name"),
            ("copilot-chat-only", "other"),
            ("ollama", "second"),
        ] {
            assert_eq!(
                save(state.clone(), headers.clone(), provider, model).await,
                StatusCode::OK
            );
        }
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A new start reads what the earlier one saved.
        let state = start(Some(file.clone()));
        assert_eq!(
            chosen(state.clone(), headers.clone(), "ollama").await,
            "second"
        );
        assert_eq!(
            chosen(state.clone(), headers.clone(), "copilot-chat-only").await,
            "other"
        );

        for (provider, model) in [
            ("unknown", "model"),
            ("ollama", ""),
            ("ollama", "model-test-token"),
        ] {
            assert_eq!(
                save(state.clone(), headers.clone(), provider, model).await,
                StatusCode::BAD_REQUEST,
                "{provider} {model}"
            );
        }
        assert_eq!(
            save(state.clone(), HeaderMap::new(), "ollama", "intruder").await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            model_choice(
                State(state.clone()),
                HeaderMap::new(),
                Query(ChoiceQuery {
                    provider: "ollama".into()
                })
            )
            .await
            .status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            chosen(state.clone(), headers.clone(), "ollama").await,
            "second"
        );

        // A damaged file is replaced by the next choice.
        std::fs::write(&file, "{damaged").unwrap();
        assert_eq!(
            chosen(state.clone(), headers.clone(), "ollama").await,
            Value::Null
        );
        assert_eq!(
            save(state.clone(), headers.clone(), "ollama", "third").await,
            StatusCode::OK
        );
        assert_eq!(chosen(state, headers.clone(), "ollama").await, "third");

        // A file others can read is not trusted, and is replaced by a private one.
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        let state = start(Some(file.clone()));
        assert_eq!(
            chosen(state.clone(), headers.clone(), "ollama").await,
            Value::Null
        );
        assert_eq!(
            save(state.clone(), headers.clone(), "ollama", "fourth").await,
            StatusCode::OK
        );
        assert_eq!(chosen(state, headers.clone(), "ollama").await, "fourth");
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A save that fails leaves no temporary file behind.
        let blocked = data.join("blocked");
        std::fs::create_dir_all(blocked.join("child")).unwrap();
        for path in [Some(blocked.clone()), None] {
            assert_eq!(
                save(start(path), headers.clone(), "ollama", "fifth").await,
                StatusCode::SERVICE_UNAVAILABLE
            );
        }
        let mut left: Vec<_> = std::fs::read_dir(&data)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["blocked", CHOICES_FILE]);
        std::fs::remove_dir_all(data).unwrap();
    }

    fn test_config(modelm8_url: String) -> config::Config {
        config::Config {
            port: 8787,
            agent_token: "test-token".into(),
            cors_origin: None,
            modelm8_url,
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
        }
    }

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
        let config = test_config(format!("http://{address}/mcp"));
        let state = Arc::new(SimpleState {
            config,
            login: Mutex::new(Login::NotStarted),
            choices: Mutex::new(None),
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
