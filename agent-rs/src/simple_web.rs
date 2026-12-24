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
use uuid::Uuid;

use crate::session_disk::{read_private, replace_private};
use crate::{
    auth_ok, chat, config, folder_picker, mcp, projects, provider, saved_chats, sessions,
    settings_store,
};

#[path = "ims_sources/mod.rs"]
pub(crate) mod ims_sources;

/// The model last used with each provider. It is kept by the agent, because the
/// web port, and with it the browser's own storage, changes between starts.
const CHOICES_FILE: &str = "web-model-choice.json";
const MAX_CHOICES_BYTES: u64 = 16 * 1024;
/// The provider and the repository chosen last, kept in the same way.
const LAST_FILE: &str = "web-last-choice.json";
static CODEX_SANDBOX_SETUP: Mutex<&str> = Mutex::new("not_started");

type Choices = BTreeMap<String, String>;

struct SimpleState {
    config: config::Config,
    /// None without a data directory. Locked while the file is read or written.
    choices: Mutex<Option<PathBuf>>,
    chats: Option<saved_chats::Store>,
    /// Where the 2c8 settings are kept between starts.
    data: Option<PathBuf>,
    /// The tray app's own settings, once it has reported them.
    desktop: Mutex<Option<Desktop>>,
}

#[derive(Clone, Debug)]
pub enum Login {
    NotStarted,
    Pending,
    Ready,
    Failed(String),
}

impl Login {
    fn json(&self) -> Value {
        match self {
            Login::NotStarted => json!({"status":"not_started"}),
            Login::Pending => json!({"status":"pending"}),
            Login::Ready => json!({"status":"ready"}),
            Login::Failed(error) => json!({"status":"failed","error":error}),
        }
    }
}

/// The sign-in state of each provider, shared by the provider routes, the older
/// browser sign-in and the settings. Kept in memory only: the sign-in itself
/// is kept by the provider.
#[derive(Clone, Debug, Default)]
pub struct Logins(
    Arc<Mutex<HashMap<String, Login>>>,
    /// Providers whose saved sign-in has been looked at since the start. The
    /// lock is held during the look, so that a second caller waits for it.
    Arc<tokio::sync::Mutex<std::collections::HashSet<String>>>,
);

impl Logins {
    fn get(&self, id: &str) -> Login {
        self.0
            .lock()
            .expect("login lock poisoned")
            .get(id)
            .cloned()
            .unwrap_or(Login::NotStarted)
    }

    fn set(&self, id: &str, login: Login) {
        self.0
            .lock()
            .expect("login lock poisoned")
            .insert(id.to_owned(), login);
    }

    /// Finds out once whether the provider already has a sign-in from before
    /// the start. Callers that arrive during the look wait for it. A look that
    /// is dropped halfway (the page was reloaded) is made again.
    async fn look_for_saved(&self, config: &config::Config, id: &str) {
        if id == "codex" {
            let mut looked = self.1.lock().await;
            if looked.contains(id) || !matches!(self.get(id), Login::NotStarted) {
                return;
            }
            if let Some(codex) = crate::codex::Config::from_environment()
                && codex.signed_in().await
                && matches!(self.get(id), Login::NotStarted)
            {
                self.set(id, Login::Ready);
            }
            looked.insert(id.to_owned());
            return;
        }
        if id != COPILOT {
            return;
        }
        let mut looked = self.1.lock().await;
        if looked.contains(id) || !matches!(self.get(id), Login::NotStarted) {
            return;
        }
        if let Some(copilot) = &config.copilot
            && copilot.browser_signed_in().await
            && matches!(self.get(id), Login::NotStarted)
        {
            self.set(id, Login::Ready);
        }
        looked.insert(id.to_owned());
    }

    /// False if a sign-in is already going on.
    fn begin(&self, id: &str) -> bool {
        let mut logins = self.0.lock().expect("login lock poisoned");
        if matches!(logins.get(id), Some(Login::Pending)) {
            return false;
        }
        logins.insert(id.to_owned(), Login::Pending);
        true
    }
}

/// The provider of the older browser sign-in routes.
const COPILOT: &str = "copilot-2c8-grounded";

struct ProviderState {
    config: config::Config,
}

pub(crate) fn provider_router(config: config::Config) -> Router {
    let state = Arc::new(ProviderState { config });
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
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd leverantör"}));
    };
    if !provider.visible(&state.config) {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    }
    if !provider.enabled(&state.config) || !provider.requires_login(&state.config) {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Leverantören har ingen inloggning"}),
        );
    }
    if !state.config.logins.begin(&id) {
        return reply(
            StatusCode::CONFLICT,
            json!({"error":"Inloggning pågår redan"}),
        );
    }
    let background = state.clone();
    tokio::spawn(async move {
        let status = match provider.login(&background.config).await {
            Ok(()) => Login::Ready,
            Err(_) => Login::Failed("Inloggningen misslyckades.".into()),
        };
        background.config.logins.set(&id, status);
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
    if provider::registered_provider(&id).is_none_or(|provider| !provider.visible(&state.config)) {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    }
    state.config.logins.look_for_saved(&state.config, &id).await;
    reply(StatusCode::OK, state.config.logins.get(&id).json())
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
    if !provider.visible(&state.config) {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Okänd provider"}));
    }
    let models = if credential.is_some() {
        provider.session_models(&state.config, credential).await
    } else {
        provider.models(&state.config).await
    };
    match models {
        Ok(models) => reply(StatusCode::OK, json!({"models":models})),
        Err(_) => reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"AI-modellerna kunde inte hämtas."}),
        ),
    }
}

pub(crate) fn router(config: config::Config, data: Option<PathBuf>) -> Router {
    let state = Arc::new(SimpleState {
        config,
        chats: data.as_deref().map(saved_chats::Store::new),
        choices: Mutex::new(data.as_ref().map(|data| data.join(CHOICES_FILE))),
        data,
        desktop: Mutex::new(None),
    });
    Router::new()
        .route("/v1/settings", get(settings).delete(forget_settings))
        .route("/v1/settings/2c8", axum::routing::put(update_settings))
        .route(
            "/v1/settings/codex",
            axum::routing::put(update_codex_settings),
        )
        .route(
            "/v1/settings/desktop",
            axum::routing::put(change_desktop).post(report_desktop),
        )
        .route(
            "/v1/settings/keep-awake",
            axum::routing::put(update_keep_awake),
        )
        .route(
            "/v1/settings/codex/sandbox",
            post(start_codex_sandbox_setup),
        )
        .route("/simple/", get(index))
        .route("/simple/app.js", get(script))
        .route("/simple/style.css", get(style))
        .route("/simple/diagram.html", get(diagram_page))
        .route("/simple/diagram.js", get(diagram_script))
        .route("/simple/mermaid.js", get(mermaid_script))
        .route("/simple/ims-run", get(ims_page))
        .route("/simple/feedback.js", get(feedback_script))
        .route("/simple/ims-run.js", get(ims_script))
        .route("/simple/ims-run.css", get(ims_style))
        .route("/v1/ims/source-manifests", post(create_source_manifest))
        .route(
            "/v1/ims/source-manifests/{manifest_id}",
            get(read_source_manifest),
        )
        .route("/simple/login", post(login).get(login_status))
        .route("/simple/models", get(models))
        .route(
            "/simple/model-choice",
            get(model_choice).post(save_model_choice),
        )
        .route(
            "/simple/last-choice",
            get(last_choice).post(save_last_choice),
        )
        .route("/simple/connect", post(connect))
        .route("/simple/repositories", get(repositories))
        .route("/simple/repository-setup", get(repository_setup))
        .route("/v1/repositories", get(repositories))
        // The saved chats are reached under both prefixes, so that the plugin,
        // which only knows /v1, and the web view share them.
        .merge(chat_routes("/simple/chats"))
        .merge(chat_routes("/v1/chats"))
        .with_state(state)
}

fn chat_routes(prefix: &str) -> Router<Arc<SimpleState>> {
    Router::new()
        .route(prefix, get(list_chats).delete(delete_chats))
        .route(&format!("{prefix}/saving"), post(set_saving))
        .route(&format!("{prefix}/track"), post(track_chat))
        .route(
            &format!("{prefix}/{{id}}"),
            get(read_chat).delete(delete_chat),
        )
        .route(&format!("{prefix}/{{id}}/open"), post(open_chat))
}

fn authorized(headers: &HeaderMap, state: &SimpleState) -> bool {
    auth_ok(
        headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok()),
        &state.config.agent_token,
    )
}

/// The chat page and the IMS page. No inline style or script, and nothing from elsewhere; a diagram
/// is an image made in a frame of this origin.
const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src data:; connect-src 'self'; frame-src 'self'; base-uri 'none'; frame-ancestors 'none'";
/// The frame that draws diagrams. Mermaid writes styles into its page; it gets nothing else.
const DIAGRAM_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; frame-ancestors 'self'";
/// Built in compressed; see third-party/mermaid.
const MERMAID: &[u8] = include_bytes!("../third-party/mermaid/mermaid.min.js.gz");

fn asset(
    headers: &HeaderMap,
    state: &SimpleState,
    kind: &'static str,
    body: &'static str,
) -> Response {
    served(headers, state, kind, PAGE_POLICY, body.as_bytes())
}

fn served(
    headers: &HeaderMap,
    state: &SimpleState,
    kind: &'static str,
    policy: &'static str,
    body: &'static [u8],
) -> Response {
    let expected = format!("127.0.0.1:{}", state.config.port);
    if headers.get(header::HOST).and_then(|h| h.to_str().ok()) != Some(expected.as_str()) {
        return StatusCode::FORBIDDEN.into_response();
    }
    (
        [
            (header::CONTENT_TYPE, kind),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, policy),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        body,
    )
        .into_response()
}

async fn diagram_page(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    served(
        &headers,
        &state,
        "text/html; charset=utf-8",
        DIAGRAM_POLICY,
        include_str!("../web/diagram.html").as_bytes(),
    )
}

async fn diagram_script(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        include_str!("../web/diagram.js"),
    )
}

async fn mermaid_script(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    let mut response = served(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        PAGE_POLICY,
        MERMAID,
    );
    if response.status() == StatusCode::OK {
        response.headers_mut().insert(
            header::CONTENT_ENCODING,
            header::HeaderValue::from_static("gzip"),
        );
    }
    response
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

async fn ims_page(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/html; charset=utf-8",
        include_str!("../web/ims-run.html"),
    )
}

async fn feedback_script(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        include_str!("../web/feedback.js"),
    )
}

async fn ims_script(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/javascript; charset=utf-8",
        include_str!("../web/ims-run.js"),
    )
}

async fn ims_style(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    asset(
        &headers,
        &state,
        "text/css; charset=utf-8",
        include_str!("../web/ims-run.css"),
    )
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SourceManifestRequest {
    project_id: Uuid,
    #[serde(default = "default_ims_mission")]
    mission_text: String,
    selection_token: String,
}

fn default_ims_mission() -> String {
    "Skapa ett ledningssystem utifrån organisationens underlag enligt JAIne:s IMS-arbetsplan."
        .into()
}

/// The assignment the agent gets: the fixed task and, word for word, what the user wrote
/// about the project.
fn ims_mission(mission: String, description: &str) -> String {
    let description = description.trim();
    if description.is_empty() {
        return mission;
    }
    format!("{mission}\n\n## Användarens grundinformation om projektet\n{description}")
}

async fn create_source_manifest(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<SourceManifestRequest>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Unauthorized"}));
    }
    let Some(data) = state.data.clone() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Projektlagring saknas"}),
        );
    };
    if !matches!(
        projects::lookup(&data, request.project_id),
        projects::ProjectLookup::Found
    ) {
        return reply(
            StatusCode::NOT_FOUND,
            json!({"error":"Projektet finns inte"}),
        );
    }
    let folder = match folder_picker::take_selected_folder(&request.selection_token) {
        Ok(folder) => folder,
        Err(error) => return reply(StatusCode::BAD_REQUEST, json!({"error":error})),
    };
    match tokio::task::spawn_blocking(move || {
        let description = projects::description(&data, request.project_id).unwrap_or_default();
        let mission = ims_mission(request.mission_text, &description);
        ims_sources::create_manifest(&data, request.project_id, mission, &folder)
    })
    .await
    {
        Ok(Ok(manifest)) => reply(
            StatusCode::CREATED,
            json!({
                "manifestId":manifest.manifest_id, "projectId":manifest.project_id,
                "missionText":manifest.mission_text, "sources":manifest.sources
            }),
        ),
        Ok(Err(error)) => reply(StatusCode::BAD_REQUEST, json!({"error":error})),
        Err(error) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":error.to_string()}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ManifestQuery {
    project_id: Uuid,
}

async fn read_source_manifest(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Path(manifest_id): Path<Uuid>,
    Query(query): Query<ManifestQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Unauthorized"}));
    }
    let Some(data) = state.data.clone() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Projektlagring saknas"}),
        );
    };
    if !matches!(
        projects::lookup(&data, query.project_id),
        projects::ProjectLookup::Found
    ) {
        return reply(
            StatusCode::NOT_FOUND,
            json!({"error":"Projektet finns inte"}),
        );
    }
    match tokio::task::spawn_blocking(move || {
        ims_sources::load_manifest(&data, query.project_id, manifest_id)
    })
    .await
    {
        Ok(Ok(manifest)) => reply(
            StatusCode::OK,
            json!({
                "manifestId":manifest.manifest_id, "projectId":manifest.project_id,
                "sources":manifest.sources
            }),
        ),
        Ok(Err(error)) => reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error":error})),
        Err(error) => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":error.to_string()}),
        ),
    }
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

async fn login(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if !state.config.logins.begin(COPILOT) {
        return reply(
            StatusCode::CONFLICT,
            json!({"error":"Inloggning pågår redan"}),
        );
    }
    let background = state.clone();
    tokio::spawn(async move {
        let result = match &background.config.copilot {
            Some(copilot) => copilot.browser_login().await,
            None => Err("Copilot är inte tillgänglig".into()),
        };
        background.config.logins.set(
            COPILOT,
            match result {
                Ok(()) => Login::Ready,
                Err(error) => Login::Failed(error),
            },
        );
    });
    reply(StatusCode::ACCEPTED, json!({"status":"pending"}))
}

async fn login_status(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    state
        .config
        .logins
        .look_for_saved(&state.config, COPILOT)
        .await;
    reply(StatusCode::OK, state.config.logins.get(COPILOT).json())
}

async fn models(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if !matches!(state.config.logins.get(COPILOT), Login::Ready) {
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
fn read_choices(path: &std::path::Path) -> Choices {
    read_private(path, MAX_CHOICES_BYTES)
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write_choices(path: &std::path::Path, choices: &Choices) -> Result<(), String> {
    let bytes = serde_json::to_vec(choices).map_err(|error| error.to_string())?;
    replace_private(path, &bytes)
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
            json!({"error":"AI-modellvalet kunde inte sparas"}),
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct LastChoice {
    provider: Option<String>,
    repository_id: Option<String>,
}

fn last_path(path: &std::path::Path) -> PathBuf {
    path.with_file_name(LAST_FILE)
}

/// The provider and repository chosen last, so that the page opens as it was left.
async fn last_choice(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let path = state.choices.lock().expect("model choice lock poisoned");
    let mut last = path
        .as_deref()
        .map(|path| read_choices(&last_path(path)))
        .unwrap_or_default();
    reply(
        StatusCode::OK,
        json!({"provider": last.remove("provider"), "repositoryId": last.remove("repositoryId")}),
    )
}

async fn save_last_choice(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(choice): Json<LastChoice>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let valid_repository = |id: &str| {
        (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    };
    if choice
        .provider
        .as_deref()
        .is_some_and(|id| provider::registered_provider(id).is_none())
        || choice
            .repository_id
            .as_deref()
            .is_some_and(|id| !valid_repository(id))
    {
        return reply(StatusCode::BAD_REQUEST, json!({"error":"Ogiltigt val"}));
    }
    let path = state.choices.lock().expect("model choice lock poisoned");
    let saved = path.as_deref().is_some_and(|path| {
        let file = last_path(path);
        let mut last = read_choices(&file);
        if let Some(provider) = choice.provider {
            last.insert("provider".into(), provider);
        }
        if let Some(repository) = choice.repository_id {
            last.insert("repositoryId".into(), repository);
        }
        write_choices(&file, &last)
            .inspect_err(|error| {
                tracing::warn!(%error, path = %file.display(), "could not save the last choice")
            })
            .is_ok()
    });
    if saved {
        reply(StatusCode::OK, json!({"status":"saved"}))
    } else {
        reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"Valet kunde inte sparas"}),
        )
    }
}

/// The saved chats and the 2c8 address they must belong to.
fn chats_for(state: &SimpleState) -> Option<(&saved_chats::Store, String)> {
    let backend = state.config.modelm8_process.as_ref()?.web_backend()?;
    Some((state.chats.as_ref()?, same_address(&backend)))
}

/// The address is typed at every start, so ways of writing it that mean the same
/// are made alike.
fn same_address(address: &str) -> String {
    reqwest::Url::parse(address)
        .map(|url| url.as_str().trim_end_matches('/').to_owned())
        .unwrap_or_else(|_| address.to_owned())
}

/// Keeps the keys the agent knows out of the saved files.
fn withhold_secrets(config: &config::Config) -> saved_chats::HoldsSecret {
    let key = config
        .modelm8_process
        .as_ref()
        .and_then(|manager| manager.web_key());
    let config = config.clone();
    Box::new(move |text| chat::contains_secret(text, &config, key.as_deref()))
}

fn unavailable(error: &str) -> Response {
    reply(StatusCode::SERVICE_UNAVAILABLE, json!({"error":error}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChatsQuery {
    repository_id: Option<String>,
}

async fn list_chats(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Query(query): Query<ChatsQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Some(store) = &state.chats else {
        return unavailable("Chattar kan inte sparas");
    };
    let chats: Vec<_> = match (chats_for(&state), &query.repository_id) {
        (Some((store, backend)), Some(repository)) => {
            let store = store.clone();
            let repository = repository.clone();
            let Ok(page) =
                tokio::task::spawn_blocking(move || store.list(&repository, &backend)).await
            else {
                return unavailable("Chatthistoriken kunde inte läsas");
            };
            page.into_iter()
                .map(|chat| {
                    json!({"id":chat.id,"title":chat.title,"provider":chat.provider,
                    "model":chat.model,"updated":chat.updated,"turns":chat.turns})
                })
                .collect()
        }
        _ => Vec::new(),
    };
    reply(
        StatusCode::OK,
        json!({"saving":store.enabled(),"chats":chats}),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Saving {
    saving: bool,
}

async fn set_saving(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<Saving>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let saved = state
        .chats
        .as_ref()
        .ok_or_else(|| "no data directory".to_string())
        .and_then(|store| store.set_enabled(request.saving));
    match saved {
        Ok(()) => reply(StatusCode::OK, json!({"saving":request.saving})),
        Err(error) => {
            tracing::warn!(%error, "could not change the chat saving");
            unavailable("Inställningen kunde inte ändras")
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Track {
    session_id: String,
}

/// Starts saving a session of this agent, including what it has said so far.
async fn track_chat(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<Track>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Some((store, backend)) = chats_for(&state) else {
        return unavailable("Anslut till 2c8 först");
    };
    let Ok(Some((repository, selection))) = sessions::read_session_binding(&request.session_id)
    else {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Chatten finns inte"}));
    };
    let Some((project_id, model_writes_blocked)) =
        sessions::freeze_project_binding(&request.session_id)
            .ok()
            .flatten()
    else {
        return unavailable("Chattens projekt kunde inte kontrolleras");
    };
    let mut chat =
        saved_chats::SavedChat::new(repository, backend, selection.provider, selection.model);
    chat.scope = Some(saved_chats::SavedChatScope {
        project_id,
        workflow_binding: None,
        model_writes_blocked,
    });
    let earlier = || {
        sessions::read_session_turns(&request.session_id)
            .ok()
            .flatten()
            .unwrap_or_default()
    };
    match store.track(
        &request.session_id,
        chat,
        earlier,
        withhold_secrets(&state.config),
    ) {
        Ok(chat) => reply(StatusCode::OK, json!({"chatId":chat})),
        Err(_) => unavailable("Chatten kunde inte sparas"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    model: String,
}

/// Continues a saved chat in a new session with the provider it was held with,
/// so its content is not sent anywhere it has not already been.
async fn open_chat(
    State(state): State<Arc<SimpleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    Json(request): Json<Open>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Some((store, backend)) = chats_for(&state) else {
        return unavailable("Anslut till 2c8 först");
    };
    let Some(saved) = store.read(&id).filter(|chat| chat.backend == backend) else {
        return reply(StatusCode::NOT_FOUND, json!({"error":"Chatten finns inte"}));
    };
    let Some(provider) = provider::registered_provider(&saved.provider) else {
        return reply(StatusCode::BAD_REQUEST, json!({"error":"Okänd provider"}));
    };
    let selection = sessions::ModelSelection {
        provider: saved.provider.clone(),
        model: request.model,
    };
    if selection.validate().is_err() || chat::contains_secret(&selection.model, &state.config, None)
    {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Ogiltigt modellval"}),
        );
    }
    let authentication = provider::SessionAuthentication {
        mode: Some("server"),
        credential: None,
    };
    let session = match provider
        .open_session(
            &state.config,
            &saved.repository_id,
            &selection.model,
            authentication,
        )
        .await
    {
        Ok(session) => session,
        Err(provider::AccessError::ModelUnavailable) => {
            return reply(
                StatusCode::BAD_REQUEST,
                json!({"error":"AI-modellen finns inte."}),
            );
        }
        Err(_) => return unavailable("Chatten kunde inte öppnas. Kontrollera inloggningen."),
    };
    // Read again, since an answer may have been saved, or the chat removed,
    // while the session was opened.
    let Some(saved) = store.resume(
        &session,
        &saved.id,
        &selection.model,
        withhold_secrets(&state.config),
    ) else {
        let _ = sessions::clear_session(&session);
        return reply(StatusCode::NOT_FOUND, json!({"error":"Chatten finns inte"}));
    };
    if let Some(scope) = &saved.scope {
        if let Some(project_id) = &scope.project_id {
            let Ok(Some((generation, _))) = sessions::read_project(&session) else {
                let _ = sessions::clear_session(&session);
                return unavailable("Chattens projektkoppling kunde inte återställas");
            };
            if !matches!(
                sessions::bind_project(&session, generation, project_id),
                Ok(sessions::BindProject::Bound)
            ) {
                let _ = sessions::clear_session(&session);
                return unavailable("Chattens projektkoppling kunde inte återställas");
            }
        } else if scope.workflow_binding.is_some() {
            let _ = sessions::clear_session(&session);
            return unavailable("Chattens projektkoppling stämmer inte");
        }
    }
    let writes_blocked = saved
        .scope
        .as_ref()
        .is_none_or(|scope| scope.model_writes_blocked || scope.workflow_binding.is_some());
    if writes_blocked && sessions::block_model_writes(&session).is_err() {
        let _ = sessions::clear_session(&session);
        return unavailable("Chattens skrivspärr kunde inte återställas");
    }
    if !matches!(sessions::freeze_project_binding(&session), Ok(Some(_))) {
        let _ = sessions::clear_session(&session);
        return unavailable("Chattens projektkoppling kunde inte låsas");
    }
    // The model sees as much of the chat as it would have within one session.
    if sessions::seed_session_turns(&session, &saved.turns).is_err() {
        return unavailable("Chatten kunde inte öppnas");
    }
    reply(
        StatusCode::CREATED,
        json!({"sessionId":session,"provider":selection.provider,"model":selection.model,
            "repositoryId":saved.repository_id,"chatId":saved.id,"saving":store.enabled(),
            "turns":saved.turns,"modelWritesBlocked":writes_blocked}),
    )
}

/// One saved chat with its turns, if it belongs to the connected 2c8 address.
async fn read_chat(
    State(state): State<Arc<SimpleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Some((store, backend)) = chats_for(&state) else {
        return unavailable("Anslut till 2c8 först");
    };
    match store.read(&id).filter(|chat| chat.backend == backend) {
        Some(chat) => reply(
            StatusCode::OK,
            json!({"id":chat.id,"title":chat.title,"provider":chat.provider,
                "model":chat.model,"updated":chat.updated,
                "repositoryId":chat.repository_id,"turns":chat.turns}),
        ),
        None => reply(StatusCode::NOT_FOUND, json!({"error":"Chatten finns inte"})),
    }
}

async fn delete_chat(
    State(state): State<Arc<SimpleState>>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    match state.chats.as_ref().map(|store| store.delete(&id)) {
        Some(Ok(true)) => reply(StatusCode::OK, json!({"status":"deleted"})),
        Some(Ok(false)) => reply(StatusCode::NOT_FOUND, json!({"error":"Chatten finns inte"})),
        _ => unavailable("Chatten kunde inte tas bort"),
    }
}

async fn delete_chats(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    match state.chats.as_ref().map(|store| store.delete_all()) {
        Some(Ok(())) => reply(StatusCode::OK, json!({"status":"deleted"})),
        _ => unavailable("Chattarna kunde inte tas bort"),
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
    apply_settings(
        &state,
        request.base_url,
        Some(request.api_key),
        request.allow_writes,
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SettingsUpdate {
    base_url: String,
    /// Left out, the saved key is kept.
    api_key: Option<String>,
    allow_writes: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CodexSettingsUpdate {
    enabled: bool,
}

async fn start_codex_sandbox_setup(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if crate::platform::layout::host_target() != Some("windows-x64") {
        return reply(
            StatusCode::NOT_FOUND,
            json!({"error":"Finns inte på den här datorn"}),
        );
    }
    let Some(codex) = crate::codex::Config::from_environment() else {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Slå på Codex först"}),
        );
    };
    {
        let mut status = CODEX_SANDBOX_SETUP.lock().expect("sandbox setup lock");
        if *status == "pending" {
            return reply(
                StatusCode::CONFLICT,
                json!({"error":"Förberedelsen pågår redan"}),
            );
        }
        *status = "pending";
    }
    tokio::spawn(async move {
        let result = codex.setup_windows_sandbox().await;
        *CODEX_SANDBOX_SETUP.lock().expect("sandbox setup lock") =
            if result.is_ok() { "ready" } else { "failed" };
    });
    reply(StatusCode::ACCEPTED, json!({"status":"pending"}))
}

async fn update_codex_settings(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<CodexSettingsUpdate>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    match state
        .data
        .as_deref()
        .map(|dir| crate::codex::set_enabled(dir, request.enabled))
    {
        Some(Ok(())) => reply(StatusCode::OK, json!({"enabled":request.enabled})),
        Some(Err(error)) => reply(StatusCode::CONFLICT, json!({"error":error})),
        None => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"Inställningen kunde inte sparas"}),
        ),
    }
}

/// The settings the tray app owns. They are here so that the web view shows and changes the
/// same ones: the tray reports them, and picks up a change made in the web view.
#[derive(Clone, Copy, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DesktopValues {
    autostart: bool,
    notify: bool,
    check_updates: bool,
    debug_log: bool,
}

#[derive(Clone, Copy, serde::Serialize)]
struct Desktop {
    values: DesktopValues,
    /// Changed in the web view and not yet taken over by the tray.
    pending: bool,
}

/// A change made in the web view. There is nothing to change without a tray app.
async fn change_desktop(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(values): Json<DesktopValues>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    match state.desktop.lock().expect("desktop lock").as_mut() {
        Some(desktop) => {
            *desktop = Desktop {
                values,
                pending: true,
            };
            reply(StatusCode::OK, json!({"status":"pending"}))
        }
        None => reply(
            StatusCode::CONFLICT,
            json!({"error":"Inställningen finns bara när JAIne körs från tray-appen"}),
        ),
    }
}

/// What the tray app has now. A change still waiting for it is not overwritten.
async fn report_desktop(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(values): Json<DesktopValues>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let mut desktop = state.desktop.lock().expect("desktop lock");
    if desktop.is_none_or(|held| !held.pending || held.values == values) {
        *desktop = Some(Desktop {
            values,
            pending: false,
        });
    }
    reply(StatusCode::OK, json!({"status":"reported"}))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepAwake {
    enabled: bool,
}

/// Whether the computer is kept awake while an IMS run works.
async fn update_keep_awake(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<KeepAwake>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    match state
        .data
        .as_deref()
        .map(|dir| crate::awake::save(dir, request.enabled))
    {
        Some(Ok(())) => reply(StatusCode::OK, json!({"enabled":request.enabled})),
        _ => reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"Inställningen kunde inte sparas"}),
        ),
    }
}

/// Changes the 2c8 settings. They are kept at once; modelM8 is started with them
/// if it still waits for them, and otherwise they are used from the next start.
async fn update_settings(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Json(request): Json<SettingsUpdate>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    apply_settings(
        &state,
        request.base_url,
        request.api_key,
        request.allow_writes,
    )
    .await
}

fn valid_api_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 4096 && key.bytes().all(|byte| (0x21..=0x7e).contains(&byte))
}

async fn apply_settings(
    state: &SimpleState,
    base_url: String,
    api_key: Option<String>,
    allow_writes: bool,
) -> Response {
    let invalid = || {
        reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Kontrollera 2c8-adressen och API-nyckeln"}),
        )
    };
    let api_key = match api_key {
        Some(key) => key,
        // The saved key is only kept for the address it was saved for. It is
        // never sent to another one.
        None => match state
            .data
            .as_deref()
            .and_then(settings_store::load)
            .filter(|saved| same_address(&saved.base_url) == same_address(&base_url))
        {
            Some(saved) => saved.api_key,
            None => {
                return reply(
                    StatusCode::BAD_REQUEST,
                    json!({"error":"Ange API-nyckeln för den nya adressen"}),
                );
            }
        },
    };
    if !valid_api_key(&api_key) || !config::safe_web_key_backend(&base_url) {
        return invalid();
    }
    let (Some(manager), Some(command)) =
        (&state.config.modelm8_process, &state.config.modelm8_command)
    else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            json!({"error":"modelM8 saknas"}),
        );
    };
    let saved = settings_store::Saved {
        base_url: base_url.clone(),
        api_key: api_key.clone(),
        allow_writes,
    };
    let keep = || match &state.data {
        Some(data) => settings_store::save(data, &saved).map_err(|error| {
            tracing::warn!(%error, "could not save the 2c8 settings");
        }),
        None => Err(()),
    };
    if !manager.awaits_web_key() {
        // modelM8 runs with the earlier settings until the next start.
        return match keep() {
            Ok(()) => reply(
                StatusCode::ACCEPTED,
                json!({"status":"saved","appliesAfterRestart":true}),
            ),
            Err(()) => reply(
                StatusCode::INTERNAL_SERVER_ERROR,
                json!({"error":"Inställningarna kunde inte sparas"}),
            ),
        };
    }
    match manager
        .start_with_web_settings(
            command,
            state.config.mcp_timeout_ms,
            api_key,
            Some((base_url, allow_writes)),
        )
        .await
    {
        Ok(()) => reply(
            StatusCode::ACCEPTED,
            json!({"status":"starting","saved":keep().is_ok()}),
        ),
        Err(()) => reply(
            StatusCode::CONFLICT,
            json!({"error":"modelM8 kunde inte starta. Starta om."}),
        ),
    }
}

/// The shared settings, for the web view and the plugin. The key is never part
/// of it.
async fn settings(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let process = state.config.modelm8_process.as_ref();
    let status = process.map(|process| process.status());
    let saved = state
        .data
        .as_deref()
        .and_then(settings_store::load)
        .is_some();
    let mut providers = Vec::new();
    for registered in provider::registered_providers() {
        if !registered.visible(&state.config) {
            continue;
        }
        let id = registered.id();
        let requires_login = registered.requires_login(&state.config);
        // A sign-in made before this start is kept by the provider.
        if requires_login {
            state.config.logins.look_for_saved(&state.config, id).await;
        }
        providers.push(json!({
            "id": id,
            "name": registered.display_name(),
            "enabled": registered.enabled(&state.config),
            "requiresLogin": requires_login,
            "login": state.config.logins.get(id).json()["status"],
        }));
    }
    reply(
        StatusCode::OK,
        json!({
            "twoC8":{
                "baseUrl": process.and_then(|process| process.web_backend()),
                "connected": status.as_ref().is_some_and(|status| status.connected()),
                "state": status.as_ref().map(|status| status.state_name()),
                "hasKey": process.is_some_and(|process| process.web_key().is_some()),
                "allowWrites": process.and_then(|process| process.web_test_writes()),
                "saved": saved,
            },
            "providers": providers,
            "codex": {
                "enabled": state.data.as_deref().is_some_and(settings_store::codex_enabled),
                "available": state.data.as_deref().is_some_and(settings_store::codex_effective_enabled),
                "windowsSandbox": crate::platform::layout::host_target() == Some("windows-x64"),
                "sandboxSetup": *CODEX_SANDBOX_SETUP.lock().expect("sandbox setup lock"),
            },
            "savedChats": {"enabled": state.chats.as_ref().is_some_and(|store| store.enabled())},
            "desktop": *state.desktop.lock().expect("desktop lock"),
            "keepAwake": {
                "supported": crate::awake::SUPPORTED && state.data.is_some(),
                "enabled": state.data.as_deref().is_some_and(crate::awake::enabled),
            },
        }),
    )
}

async fn forget_settings(State(state): State<Arc<SimpleState>>, headers: HeaderMap) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    if let Some(data) = &state.data
        && let Err(error) = settings_store::forget(data)
    {
        tracing::warn!(%error, "could not forget the 2c8 settings");
        return reply(
            StatusCode::INTERNAL_SERVER_ERROR,
            json!({"error":"Inställningarna kunde inte tas bort"}),
        );
    }
    reply(StatusCode::OK, json!({"status":"forgotten"}))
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
            json!({"error":format!("Repona kunde inte hämtas: {error}")}),
        ),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SetupQuery {
    repository_id: String,
    #[serde(default)]
    primary: Option<String>,
    #[serde(default)]
    secondary: Option<String>,
}

/// The first array found in a tool result, whatever the tool names it.
pub(crate) fn first_array(value: &Value) -> Option<Vec<Value>> {
    match value {
        Value::Array(rows) => Some(rows.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|v| first_array(&v)),
        Value::Object(map) => [
            "data",
            "repositories",
            "languages",
            "models",
            "items",
            "results",
            "content",
        ]
        .iter()
        .find_map(|key| map.get(*key).and_then(first_array)),
        _ => None,
    }
}

fn language_text(row: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(map) = row.as_object() {
        for value in map.values() {
            if let Some(text) = value.as_str() {
                parts.push(text.to_lowercase().replace('-', "_"));
            }
        }
    }
    parts.join(" ")
}

fn language_matches(row: &Value, code: &str) -> bool {
    let code = code.to_lowercase().replace('-', "_");
    let text = language_text(row);
    let names: &[&str] = match code.split('_').next().unwrap_or("") {
        "sv" => &["svenska", "swedish"],
        "en" => &["english", "engelska"],
        "nb" | "no" => &["norsk", "norwegian"],
        "da" => &["dansk", "danish"],
        "fi" => &["suomi", "finnish", "finska"],
        "de" => &["deutsch", "german", "tyska"],
        _ => &[],
    };
    text.split_whitespace().any(|part| part == code)
        || (!code.is_empty() && text.contains(&code))
        || names.iter().any(|name| text.contains(name))
}

fn row_id(row: &Value) -> Option<String> {
    let id = row.get("uuid").or_else(|| row.get("id"))?.as_str()?;
    Some(uuid::Uuid::parse_str(id).ok()?.to_string())
}

fn row_label(row: &Value) -> String {
    ["name", "title", "locale", "code"]
        .iter()
        .find_map(|key| row.get(*key).and_then(Value::as_str))
        .unwrap_or("")
        .to_owned()
}

/// Reads languages and model presence for the selected repository.
async fn repository_setup(
    State(state): State<Arc<SimpleState>>,
    headers: HeaderMap,
    Query(query): Query<SetupQuery>,
) -> Response {
    if !authorized(&headers, &state) {
        return reply(StatusCode::UNAUTHORIZED, json!({"error":"Obehörig"}));
    }
    let Ok(repository) = uuid::Uuid::parse_str(&query.repository_id) else {
        return reply(
            StatusCode::BAD_REQUEST,
            json!({"error":"Ogiltigt repository"}),
        );
    };
    let repository = repository.to_string();
    let languages = match mcp::call_discovered_modelm8_tool(
        &state.config,
        "list_languages",
        json!({"repositoryId": repository}),
    )
    .await
    {
        Ok(result) => result
            .structured
            .as_ref()
            .and_then(first_array)
            .or_else(|| first_array(&Value::String(result.text)))
            .unwrap_or_default(),
        Err(error) => {
            return reply(
                StatusCode::SERVICE_UNAVAILABLE,
                json!({"error": format!("Språken kunde inte hämtas: {error}")}),
            );
        }
    };
    let rows: Vec<(String, String, Value)> = languages
        .into_iter()
        .filter_map(|row| Some((row_id(&row)?, row_label(&row), row)))
        .collect();
    let mut ordered: Vec<&(String, String, Value)> = Vec::new();
    let mut matched = true;
    for code in [query.primary.as_deref(), query.secondary.as_deref()]
        .into_iter()
        .flatten()
    {
        match rows
            .iter()
            .find(|row| !ordered.iter().any(|o| o.0 == row.0) && language_matches(&row.2, code))
        {
            Some(row) => ordered.push(row),
            None => matched = false,
        }
    }
    if ordered.is_empty() {
        ordered = rows.iter().collect();
    }
    // First page of models: enough to say whether the repository is empty.
    let models = match mcp::call_modelm8_tool(
        &state.config,
        "find_models",
        json!({"repositoryId": repository, "maxResults": "1"}),
    )
    .await
    {
        Ok(result) => result
            .structured
            .as_ref()
            .and_then(first_array)
            .or_else(|| first_array(&Value::String(result.text)))
            .map(|rows| rows.len()),
        Err(_) => None,
    };
    reply(
        StatusCode::OK,
        json!({
            "languages": ordered.iter().map(|row| json!({"id": row.0, "label": row.1})).collect::<Vec<_>>(),
            "allLanguages": rows.iter().map(|row| json!({"id": row.0, "label": row.1, "default": row.2.get("defaultLanguage").and_then(Value::as_bool).unwrap_or(false)})).collect::<Vec<_>>(),
            "primaryAndSecondaryMatched": matched && !ordered.is_empty(),
            "found": rows.len(),
            "models": models,
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_manifest_request_has_a_built_in_mission() {
        let request: SourceManifestRequest = serde_json::from_value(json!({
            "projectId": "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "selectionToken": "selection"
        }))
        .unwrap();
        assert_eq!(request.mission_text, default_ims_mission());
    }

    #[test]
    fn the_project_description_is_part_of_the_assignment() {
        assert_eq!(ims_mission("Uppdrag".into(), "  "), "Uppdrag");
        let mission = ims_mission(
            "Uppdrag".into(),
            "Svenska och engelska.\nRepot ska heta TechSeed IMS.\n",
        );
        assert_eq!(
            mission,
            "Uppdrag\n\n## Användarens grundinformation om projektet\nSvenska och engelska.\nRepot ska heta TechSeed IMS."
        );
    }

    #[test]
    fn languages_are_matched_by_code_or_name_and_models_found_in_any_array() {
        let swedish = json!({"uuid": "11111111-1111-4111-8111-111111111111", "name": "Svenska", "locale": "sv-SE"});
        let english = json!({"uuid": "22222222-2222-4222-8222-222222222222", "name": "English"});
        assert!(language_matches(&swedish, "sv_SE"));
        assert!(language_matches(&english, "en_GB"));
        assert!(!language_matches(&english, "sv_SE"));
        assert_eq!(
            row_id(&swedish).as_deref(),
            Some("11111111-1111-4111-8111-111111111111")
        );
        assert_eq!(row_label(&english), "English");
        assert_eq!(
            first_array(&json!({"models": [1, 2]})).map(|rows| rows.len()),
            Some(2)
        );
        assert_eq!(
            first_array(&json!("{\"data\": []}")).map(|rows| rows.len()),
            Some(0)
        );
        assert!(first_array(&json!({"total": 0})).is_none());
    }
    use axum::routing::post;

    #[tokio::test]
    async fn the_last_provider_and_repository_are_kept_between_starts() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("last-choice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        let start = || {
            Arc::new(SimpleState {
                desktop: Mutex::new(None),
                config: test_config(String::new()),
                choices: Mutex::new(Some(data.join(CHOICES_FILE))),
                chats: None,
                data: None,
            })
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let save = |state: Arc<SimpleState>, headers: HeaderMap, body: Value| async move {
            save_last_choice(
                State(state),
                headers,
                Json(serde_json::from_value(body).unwrap()),
            )
            .await
            .status()
        };
        let read = |state: Arc<SimpleState>, headers: HeaderMap| async move {
            let response = last_choice(State(state), headers).await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = axum::body::to_bytes(response.into_body(), 4096)
                .await
                .unwrap();
            serde_json::from_slice::<Value>(&body).unwrap()
        };
        assert_eq!(
            read(start(), headers.clone()).await,
            json!({"provider": null, "repositoryId": null})
        );
        // The parts are saved one by one.
        let repository = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        assert_eq!(
            save(start(), headers.clone(), json!({"provider": "ollama"})).await,
            StatusCode::OK
        );
        assert_eq!(
            save(
                start(),
                headers.clone(),
                json!({"repositoryId": repository})
            )
            .await,
            StatusCode::OK
        );
        assert_eq!(
            read(start(), headers.clone()).await,
            json!({"provider": "ollama", "repositoryId": repository})
        );
        for bad in [
            json!({"provider": "unknown"}),
            json!({"repositoryId": ""}),
            json!({"repositoryId": "../etc"}),
        ] {
            assert_eq!(
                save(start(), headers.clone(), bad.clone()).await,
                StatusCode::BAD_REQUEST,
                "{bad}"
            );
        }
        assert_eq!(
            save(start(), HeaderMap::new(), json!({"provider": "ollama"})).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            last_choice(State(start()), HeaderMap::new()).await.status(),
            StatusCode::UNAUTHORIZED
        );
        std::fs::remove_dir_all(data).unwrap();
    }

    #[tokio::test]
    async fn model_choice_is_kept_per_provider_between_starts() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("model-choice-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data).unwrap();
        let file = data.join(CHOICES_FILE);
        let start = |path: Option<PathBuf>| {
            Arc::new(SimpleState {
                desktop: Mutex::new(None),
                config: test_config(String::new()),
                choices: Mutex::new(path),
                chats: None,
                data: None,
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
        assert!(crate::platform::private_fs::is_private_file(
            &std::fs::File::open(&file).unwrap()
        ));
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        // Unrun: gives "Everyone" read access.
        #[cfg(windows)]
        assert!(
            std::process::Command::new("icacls")
                .arg(&file)
                .args(["/grant", "*S-1-1-0:(R)"])
                .status()
                .unwrap()
                .success()
        );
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
        assert!(crate::platform::private_fs::is_private_file(
            &std::fs::File::open(&file).unwrap()
        ));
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
            logins: Default::default(),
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

    #[tokio::test]
    async fn a_saved_chat_is_listed_continued_and_deleted() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let ollama = Router::new().route(
            "/api/tags",
            get(|| async { Json(json!({"models":[{"name":"local-model"}]})) }),
        );
        let server = tokio::spawn(async move { axum::serve(listener, ollama).await.unwrap() });
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("saved-chat-web-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&data).unwrap();
        let manager = Arc::new(mcp::StdioManager::pending_web_key());
        let mut config = test_config(String::new());
        config.ollama_base_url = format!("http://{address}");
        config.ollama_timeout_ms = 5000;
        config.modelm8_process = Some(manager.clone());
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config,
            choices: Mutex::new(None),
            chats: Some(saved_chats::Store::new(&data)),
            data: None,
        });
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        async fn body(response: Response, expected: StatusCode) -> Value {
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), 65536)
                .await
                .unwrap();
            let value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(status, expected, "{value}");
            value
        }
        let repository = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let session = sessions::create_model_session(
            repository,
            sessions::ModelSelection {
                provider: "ollama".into(),
                model: "local-model".into(),
            },
            None,
        )
        .unwrap();
        let track = |headers: HeaderMap, session: &str| {
            track_chat(
                State(state.clone()),
                headers,
                Json(Track {
                    session_id: session.into(),
                }),
            )
        };
        let list = || async {
            let query = ChatsQuery {
                repository_id: Some(repository.into()),
            };
            let response = list_chats(State(state.clone()), headers.clone(), Query(query)).await;
            body(response, StatusCode::OK).await
        };
        let open = |id: String, model: &str| {
            open_chat(
                State(state.clone()),
                Path(id),
                headers.clone(),
                Json(Open {
                    model: model.into(),
                }),
            )
        };
        let saving = |headers: HeaderMap, saving: bool| {
            set_saving(State(state.clone()), headers, Json(Saving { saving }))
        };

        assert_eq!(list().await, json!({"saving":false,"chats":[]}));
        body(saving(headers.clone(), true).await, StatusCode::OK).await;
        // Without a 2c8 connection there is nothing a chat could belong to.
        body(
            track(headers.clone(), &session).await,
            StatusCode::SERVICE_UNAVAILABLE,
        )
        .await;
        manager.connect_web_backend_for_test("https://first.invalid/api");
        body(
            track(headers.clone(), "unknown").await,
            StatusCode::NOT_FOUND,
        )
        .await;
        sessions::append_session_turn(&session, sessions::TurnRole::User, "Visa roller").unwrap();
        body(track(headers.clone(), &session).await, StatusCode::OK).await;
        sessions::append_session_turn(
            &session,
            sessions::TurnRole::Assistant,
            "Nio roller, test-token",
        )
        .unwrap();
        let listed = list().await;
        assert_eq!(listed["saving"], true);
        assert_eq!(listed["chats"][0]["title"], "Visa roller");
        assert_eq!(listed["chats"][0]["turns"], 2);
        let id = listed["chats"][0]["id"].as_str().unwrap().to_owned();

        body(
            open(id.clone(), "missing-model").await,
            StatusCode::BAD_REQUEST,
        )
        .await;
        let opened = body(open(id.clone(), "local-model").await, StatusCode::CREATED).await;
        assert_eq!(opened["saving"], true);
        assert_eq!(opened["modelWritesBlocked"], false);
        assert_eq!(opened["repositoryId"], repository);
        assert_eq!(opened["turns"][0]["content"], "Visa roller");
        // The key never reached the file.
        assert!(!opened.to_string().contains("test-token"));
        let continued = opened["sessionId"].as_str().unwrap().to_owned();
        assert_ne!(continued, session);
        assert_eq!(sessions::get_session_turns(&continued).unwrap().len(), 2);
        sessions::append_session_turn(&continued, sessions::TurnRole::User, "Mer").unwrap();
        assert_eq!(list().await["chats"][0]["turns"], 3);

        // The address written another way is the same address.
        manager.connect_web_backend_for_test("HTTPS://First.invalid:443/api/");
        assert_eq!(list().await["chats"][0]["id"], id);

        // Turned off, a chat can be continued but is left as it was.
        body(saving(headers.clone(), false).await, StatusCode::OK).await;
        let opened = body(open(id.clone(), "local-model").await, StatusCode::CREATED).await;
        assert_eq!(opened["saving"], false);
        let unsaved = opened["sessionId"].as_str().unwrap().to_owned();
        sessions::append_session_turn(&unsaved, sessions::TurnRole::User, "Osparat").unwrap();
        assert_eq!(list().await["chats"][0]["turns"], 3);
        // Turned on again, it continues the same chat.
        body(saving(headers.clone(), true).await, StatusCode::OK).await;
        let tracked = body(track(headers.clone(), &unsaved).await, StatusCode::OK).await;
        assert_eq!(tracked["chatId"], id);
        sessions::append_session_turn(&unsaved, sessions::TurnRole::User, "Sparat").unwrap();
        let listed = list().await;
        assert_eq!(listed["chats"].as_array().unwrap().len(), 1);
        assert_eq!(listed["chats"][0]["turns"], 4);

        let project_session = sessions::create_model_session(
            repository,
            sessions::ModelSelection {
                provider: "ollama".into(),
                model: "local-model".into(),
            },
            None,
        )
        .unwrap();
        let project_id = uuid::Uuid::new_v4().to_string();
        let generation = sessions::read_project(&project_session).unwrap().unwrap().0;
        assert_eq!(
            sessions::bind_project(&project_session, generation, &project_id).unwrap(),
            sessions::BindProject::Bound
        );
        sessions::append_session_turn(&project_session, sessions::TurnRole::User, "Pilot").unwrap();
        let saved_project = body(
            track(headers.clone(), &project_session).await,
            StatusCode::OK,
        )
        .await;
        let project_chat = saved_project["chatId"].as_str().unwrap();
        let reopened = body(
            open(project_chat.into(), "local-model").await,
            StatusCode::CREATED,
        )
        .await;
        let reopened_session = reopened["sessionId"].as_str().unwrap();
        assert_eq!(
            sessions::read_project(reopened_session).unwrap().unwrap().1,
            Some(project_id.clone())
        );
        assert_eq!(reopened["modelWritesBlocked"], false);

        let legacy_session = sessions::create_model_session(
            repository,
            sessions::ModelSelection {
                provider: "ollama".into(),
                model: "local-model".into(),
            },
            None,
        )
        .unwrap();
        let (store, backend) = chats_for(&state).unwrap();
        let legacy = saved_chats::SavedChat::new(
            repository.into(),
            backend,
            "ollama".into(),
            "local-model".into(),
        );
        let legacy_id = store
            .track(
                &legacy_session,
                legacy,
                || {
                    vec![sessions::ChatTurn {
                        created_at: None,
                        stats: None,
                        role: sessions::TurnRole::User,
                        content: "Äldre chatt".into(),
                    }]
                },
                Box::new(|_| false),
            )
            .unwrap();
        let old_opened = body(open(legacy_id, "local-model").await, StatusCode::CREATED).await;
        let old_session = old_opened["sessionId"].as_str().unwrap();
        assert_eq!(old_opened["modelWritesBlocked"], true);
        assert!(sessions::model_writes_blocked(old_session).unwrap());
        let old_generation = sessions::read_project(old_session).unwrap().unwrap().0;
        assert_eq!(
            sessions::bind_project(old_session, old_generation, &project_id).unwrap(),
            sessions::BindProject::Conflict
        );
        for id in [
            &project_session,
            reopened_session,
            &legacy_session,
            old_session,
        ] {
            sessions::clear_session(id).unwrap();
        }

        for response in [
            saving(HeaderMap::new(), true).await,
            track(HeaderMap::new(), &session).await,
            list_chats(
                State(state.clone()),
                HeaderMap::new(),
                Query(ChatsQuery {
                    repository_id: None,
                }),
            )
            .await,
            open_chat(
                State(state.clone()),
                Path(id.clone()),
                HeaderMap::new(),
                Json(Open {
                    model: "local-model".into(),
                }),
            )
            .await,
            delete_chat(State(state.clone()), Path(id.clone()), HeaderMap::new()).await,
            delete_chats(State(state.clone()), HeaderMap::new()).await,
        ] {
            body(response, StatusCode::UNAUTHORIZED).await;
        }

        // Another 2c8 address neither lists nor opens the chat.
        manager.connect_web_backend_for_test("https://other.invalid/api");
        assert_eq!(list().await["chats"], json!([]));
        body(open(id.clone(), "local-model").await, StatusCode::NOT_FOUND).await;
        for expected in [StatusCode::OK, StatusCode::NOT_FOUND] {
            let response =
                delete_chat(State(state.clone()), Path(id.clone()), headers.clone()).await;
            body(response, expected).await;
        }
        body(
            delete_chats(State(state.clone()), headers.clone()).await,
            StatusCode::OK,
        )
        .await;
        for session in [session, continued, unsaved] {
            sessions::clear_session(&session).unwrap();
        }
        server.abort();
        std::fs::remove_dir_all(data).unwrap();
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
            desktop: Mutex::new(None),
            config,
            choices: Mutex::new(None),
            chats: None,
            data: None,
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

    #[tokio::test]
    async fn settings_update_checks_address_and_key_and_needs_the_token() {
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            choices: Mutex::new(None),
            chats: None,
            data: None,
        });
        let update = |base: &str, key: Option<&str>| SettingsUpdate {
            base_url: base.into(),
            api_key: key.map(Into::into),
            allow_writes: false,
        };
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let status = |response: Response| response.status();
        assert_eq!(
            status(
                update_settings(
                    State(state.clone()),
                    HeaderMap::new(),
                    Json(update("https://example.test", Some("key")))
                )
                .await
            ),
            StatusCode::UNAUTHORIZED
        );
        // No key given and none saved.
        assert_eq!(
            status(
                update_settings(
                    State(state.clone()),
                    headers.clone(),
                    Json(update("https://example.test", None))
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
        // An address that may not carry the key.
        assert_eq!(
            status(
                update_settings(
                    State(state.clone()),
                    headers.clone(),
                    Json(update("http://example.test", Some("key")))
                )
                .await
            ),
            StatusCode::BAD_REQUEST
        );
        // Valid, but this configuration has no modelM8.
        assert_eq!(
            status(
                update_settings(
                    State(state),
                    headers,
                    Json(update("https://example.test", Some("key")))
                )
                .await
            ),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[tokio::test]
    async fn the_saved_key_is_never_used_for_another_address() {
        let dir = std::env::temp_dir().join(format!("jaine-keep-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&dir).unwrap();
        settings_store::save(
            &dir,
            &settings_store::Saved {
                base_url: "https://example.test/mt".into(),
                api_key: "saved-key".into(),
                allow_writes: false,
            },
        )
        .unwrap();
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            choices: Mutex::new(None),
            chats: None,
            data: Some(dir.clone()),
        });
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let put = |base: &str| {
            update_settings(
                State(state.clone()),
                headers.clone(),
                Json(SettingsUpdate {
                    base_url: base.into(),
                    api_key: None,
                    allow_writes: false,
                }),
            )
        };
        assert_eq!(
            put("https://other.example/mt").await.status(),
            StatusCode::BAD_REQUEST
        );
        // The same address, also written differently, keeps the key (this
        // configuration has no modelM8, which comes after the key check).
        assert_eq!(
            put("https://EXAMPLE.test/mt/").await.status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        assert_eq!(
            settings_store::load(&dir).unwrap().base_url,
            "https://example.test/mt"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn codex_setting_requires_authentication_and_is_persisted() {
        let dir = std::env::temp_dir().join(format!("jaine-codex-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&dir).unwrap();
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            choices: Mutex::new(None),
            chats: None,
            data: Some(dir.clone()),
        });
        let response = update_codex_settings(
            State(state.clone()),
            HeaderMap::new(),
            Json(CodexSettingsUpdate { enabled: true }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert!(!settings_store::codex_enabled(&dir));
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let response = update_codex_settings(
            State(state),
            headers,
            Json(CodexSettingsUpdate { enabled: true }),
        )
        .await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(settings_store::codex_enabled(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn codex_sandbox_setup_requires_authentication() {
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            choices: Mutex::new(None),
            chats: None,
            data: None,
        });
        let response = start_codex_sandbox_setup(State(state), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn settings_report_providers_and_logins_without_a_key() {
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            choices: Mutex::new(None),
            chats: None,
            data: None,
        });
        assert_eq!(
            settings(State(state.clone()), HeaderMap::new())
                .await
                .status(),
            StatusCode::UNAUTHORIZED
        );
        state.config.logins.set(COPILOT, Login::Ready);
        let mut headers = HeaderMap::new();
        headers.insert(header::AUTHORIZATION, "Bearer test-token".parse().unwrap());
        let response = settings(State(state), headers).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = axum::body::to_bytes(response.into_body(), 8192)
            .await
            .unwrap();
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(!text.to_lowercase().contains("apikey"));
        let body: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(body["twoC8"]["connected"], json!(false));
        assert_eq!(body["savedChats"]["enabled"], json!(false));
        let providers = body["providers"].as_array().unwrap();
        let copilot = providers.iter().find(|p| p["id"] == COPILOT);
        if let Some(copilot) = copilot {
            assert_eq!(copilot["login"], json!("ready"));
        }
    }

    #[tokio::test]
    async fn saved_chats_answer_alike_under_both_prefixes() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = router(test_config(String::new()), None);
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        for prefix in ["/simple/chats", "/v1/chats"] {
            for path in ["", "/some-chat"] {
                let url = format!("http://{address}{prefix}{path}");
                let without = client.get(&url).send().await.unwrap();
                assert_eq!(without.status(), 401, "{url}");
                let with = client
                    .get(&url)
                    .bearer_auth("test-token")
                    .send()
                    .await
                    .unwrap();
                assert_eq!(with.status(), 503, "{url}");
            }
        }
        let response = client
            .get(format!("http://{address}/v1/repositories"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), 401);
        server.abort();
    }

    #[tokio::test]
    async fn source_manifest_read_requires_auth_and_the_owning_project() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ims-manifest-route-{}", Uuid::new_v4()));
        let data = root.join("Data");
        let folder = root.join("sources");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("uppdrag.txt"), "Pilot Sälj").unwrap();
        let config = test_config(String::new());
        let app = crate::router_with_project_data(config.clone(), Some(data.clone()))
            .merge(router(config, Some(data.clone())));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = reqwest::Client::new();
        let project: Value = client
            .post(format!("http://{address}/v1/projects"))
            .bearer_auth("test-token")
            .json(&json!({"name":"IMS"}))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let project_id = Uuid::parse_str(project["id"].as_str().unwrap()).unwrap();
        let manifest = ims_sources::create_manifest(
            &data,
            project_id,
            "Hela uppdraget".into(),
            folder.to_str().unwrap(),
        )
        .unwrap();
        assert_eq!(
            manifest.sources[0].original_sha256.as_deref(),
            Some(
                crate::folder_extract::file_sha256(&folder.join("uppdrag.txt"))
                    .unwrap()
                    .as_str()
            )
        );
        let context = ims_sources::agent_context(&data, project_id, manifest.manifest_id).unwrap();
        assert_eq!(
            context.manifest_summary["sourceFolder"],
            crate::folder_extract::plain_path(folder.clone())
                .to_str()
                .unwrap()
        );
        let url = format!(
            "http://{address}/v1/ims/source-manifests/{}?projectId={project_id}",
            manifest.manifest_id
        );
        assert_eq!(
            client.get(&url).send().await.unwrap().status(),
            StatusCode::UNAUTHORIZED
        );
        let response: Value = client
            .get(&url)
            .bearer_auth("test-token")
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(response["sources"][0]["name"], "uppdrag.txt");
        assert!(response.get("missionText").is_none());
        let other = format!(
            "http://{address}/v1/ims/source-manifests/{}?projectId={}",
            manifest.manifest_id,
            Uuid::new_v4()
        );
        assert_eq!(
            client
                .get(other)
                .bearer_auth("test-token")
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND
        );
        server.abort();
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn the_tray_settings_are_shown_and_changed_in_the_web_view() {
        let state = Arc::new(SimpleState {
            desktop: Mutex::new(None),
            config: test_config(String::new()),
            chats: None,
            choices: Mutex::new(None),
            data: None,
        });
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            format!("Bearer {}", state.config.agent_token)
                .parse()
                .unwrap(),
        );
        let values = |notify: bool| DesktopValues {
            autostart: false,
            notify,
            check_updates: true,
            debug_log: false,
        };
        let change =
            |notify| change_desktop(State(state.clone()), headers.clone(), Json(values(notify)));
        let report =
            |notify| report_desktop(State(state.clone()), headers.clone(), Json(values(notify)));
        let held = || {
            state
                .desktop
                .lock()
                .unwrap()
                .map(|desktop| (desktop.values.notify, desktop.pending))
        };
        assert_eq!(
            change(false).await.status(),
            StatusCode::CONFLICT,
            "no tray"
        );
        report(true).await;
        assert_eq!(held(), Some((true, false)));
        assert_eq!(change(false).await.status(), StatusCode::OK);
        report(true).await;
        assert_eq!(held(), Some((false, true)), "the change waits for the tray");
        report(false).await;
        assert_eq!(held(), Some((false, false)), "taken over");
        report(true).await;
        assert_eq!(held(), Some((true, false)), "changed in the tray");
    }
}
