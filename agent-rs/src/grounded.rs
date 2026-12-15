use serde_json::{Value, json};
use uuid::Uuid;

use crate::chat::{ChatRequest, ChatResponse, format_repo_list, resolve_repository_id};
use crate::config::Config;
use crate::mcp::{McpError, McpTextResult, call_modelm8_tool};
use crate::provider::{LlmProvider, Message, ProviderError, ProviderErrorKind};
use crate::sessions::{
    Source, SourceKind, TurnRole, append_session_turn, get_session_source, pending_role_process,
    set_pending_role_process, set_session_source,
};

#[derive(Debug)]
pub(crate) enum GroundedError {
    Session(String),
    Modelm8(String),
    Planner(ProviderErrorKind, String),
}

impl std::fmt::Display for GroundedError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Session(message) | Self::Modelm8(message) | Self::Planner(_, message) => {
                f.write_str(message)
            }
        }
    }
}

impl From<String> for GroundedError {
    fn from(message: String) -> Self {
        Self::Session(message)
    }
}

fn planner_tools() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "source_role",
                "description": "Find a named role in 2c8 and show its responsibilities. Do not use for documents, reviews or general questions.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "The role's exact name or UUID, verbatim from the question. Empty string only for an explicit follow-up question about the previous object." }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_process",
                "description": "Find and describe a named process model in 2c8. Do not use for reviews, documents or general questions.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "The process model's exact name or UUID, verbatim from the question. Empty string only for an explicit follow-up question about the previous object." }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_review",
                "description": "Review a process model, only on an explicit request for a review. Give the model name or UUID verbatim, or an empty query for the current or previous model.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string" }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_models",
                "description": "List process models, optionally filtered by name. Do not describe a single model.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Model name or part of a name verbatim from the question, or an empty string for all models." }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_model_roles",
                "description": "List the roles in a process model. Also use when the question refers to a previously selected model.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Model name or UUID verbatim from the question, or an empty string for the previously selected model." }
                    },
                    "required": ["query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_role_in_model",
                "description": "Check a named role in a named process model, for example 'Finns Koncern-VD i modellen ledningens genomgång?' (is the group CEO in the management review model?).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": { "type": "string", "description": "Model name or UUID verbatim from the question." },
                        "role_query": { "type": "string", "description": "Role name verbatim from the question." }
                    },
                    "required": ["query", "role_query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "source_repositories",
                "description": "List the available repositories, only when the user asks for a repository list.",
                "parameters": { "type": "object", "properties": {} }
            }
        }
    ])
}

fn payload(result: McpTextResult) -> Result<Value, String> {
    let value = match result.structured {
        Some(value) => value,
        None => serde_json::from_str(&result.text)
            .map_err(|e| format!("modelM8 returnerade inte giltig JSON: {e}"))?,
    };
    if !value.is_object() {
        return Err("modelM8 returnerade ett oväntat resultatformat".into());
    }
    if value.get("preview").is_some() && value["truncated"] == true {
        return Err("modelM8:s svar är trunkerat; begränsa sökningen".into());
    }
    Ok(value)
}

fn required_text<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("modelM8:s resultat saknar {field}"))
}

fn follow_up(message: &str) -> bool {
    let lower = message.to_lowercase();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty());
    words.into_iter().any(|word| {
        matches!(
            word,
            "den"
                | "det"
                | "dess"
                | "denna"
                | "samma"
                | "föregående"
                | "hen"
                | "han"
                | "hon"
                | "honom"
                | "henne"
                | "hens"
                | "hans"
                | "hennes"
        )
    }) || lower.contains("berätta mer")
        || lower.contains("förklara mer")
        || lower.contains("utveckla")
}

fn refers_to_person(message: &str) -> bool {
    message
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|word| {
            matches!(
                word,
                "hen" | "han" | "hon" | "honom" | "henne" | "hens" | "hans" | "hennes"
            )
        })
}

fn refers_to_current_model(message: &str) -> bool {
    let message = message.to_lowercase();
    [
        "denna modell",
        "den här modell",
        "den modellen",
        "denna process",
        "den här processen",
        "aktuell modell",
        "aktuella modellen",
        "aktuell processmodell",
        "aktuella processmodellen",
        "granska modellen",
        "granskning av modellen",
    ]
    .iter()
    .any(|phrase| message.contains(phrase))
}

fn asks_for_review(message: &str) -> bool {
    let message = message.to_lowercase();
    let words: Vec<_> = message.split(|c: char| !c.is_alphanumeric()).collect();
    !words
        .iter()
        .any(|word| matches!(*word, "inte" | "aldrig" | "not" | "never"))
        && words.into_iter().any(|word| {
            matches!(
                word,
                "granska"
                    | "granskar"
                    | "granskning"
                    | "granskningen"
                    | "granskningsresultat"
                    | "kvalitetsgranska"
                    | "kvalitetsgranskning"
                    | "review"
            )
        })
}

fn asks_for_model_roles(message: &str) -> bool {
    let words: Vec<_> = message
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    words
        .iter()
        .any(|w| matches!(w.as_str(), "roller" | "rollerna"))
        && words
            .iter()
            .any(|w| matches!(w.as_str(), "modell" | "modellen" | "process" | "processen"))
}

fn asks_for_models(message: &str) -> bool {
    let words: Vec<_> = message
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    words
        .iter()
        .any(|w| matches!(w.as_str(), "modeller" | "modellerna"))
        && words
            .iter()
            .any(|w| matches!(w.as_str(), "lista" | "listan" | "vilka" | "alla"))
}

fn asks_if_role_is_in_model(message: &str) -> bool {
    let message = message.to_lowercase();
    message.contains("finns ")
        && (message.contains(" i modellen ") || message.contains(" i processmodellen "))
}

fn contains_role_name(message: &str, role: &str) -> bool {
    let message = message.to_lowercase();
    let role = role.to_lowercase();
    message.match_indices(&role).any(|(start, _)| {
        let is_name_char = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_');
        !message[..start]
            .chars()
            .next_back()
            .is_some_and(is_name_char)
            && !message[start + role.len()..]
                .chars()
                .next()
                .is_some_and(is_name_char)
    })
}

/// Calls a reading tool and reports it as progress of the turn.
async fn read_modelm8(config: &Config, tool: &str, args: Value) -> Result<McpTextResult, McpError> {
    crate::approvals::running(tool, call_modelm8_tool(config, tool, args)).await
}

async fn search_sources(
    config: &Config,
    repository_id: &str,
    kind: SourceKind,
    query: &str,
    tools_used: &mut Vec<String>,
) -> Result<Vec<Source>, String> {
    let (tool, key, args) = match kind {
        SourceKind::Role => (
            "search_symbols",
            "symbols",
            json!({
                "repositoryId": repository_id, "query": query, "objectType": "role", "maxResults": "500"
            }),
        ),
        SourceKind::Process => (
            "find_models",
            "models",
            json!({
                "repositoryId": repository_id, "query": query, "maxResults": "500"
            }),
        ),
    };
    tools_used.push(tool.into());
    let result = payload(
        read_modelm8(config, tool, args)
            .await
            .map_err(|e| e.to_string())?,
    )?;
    let rows = result[key]
        .as_array()
        .ok_or_else(|| format!("modelM8:s resultat saknar {key}"))?;
    rows.iter()
        // find_models lists every kind of model; only these describe a process.
        .filter(|row| !matches!(kind, SourceKind::Process) || describes_a_process(row))
        .map(|row| {
            let title = required_text(row, "title")?;
            let id = required_text(row, "uuid")?;
            Uuid::parse_str(id).map_err(|_| "modelM8 returnerade ett ogiltigt UUID".to_string())?;
            Ok(Source {
                repository_id: repository_id.into(),
                kind,
                id: id.into(),
                title: title.into(),
            })
        })
        .collect()
}

async fn select_source(
    config: &Config,
    req: &ChatRequest,
    session_id: &str,
    kind: SourceKind,
    query: &str,
    tools_used: &mut Vec<String>,
) -> Result<Result<Source, String>, GroundedError> {
    let repo = &req.context.repository_id;
    let query = query.trim();
    if query.is_empty() {
        if follow_up(&req.message)
            && let Some(source) = get_session_source(session_id, repo)?
            && source.kind == kind
        {
            return Ok(Ok(source));
        }
        return Ok(Err(
            "Ange namnet på rollen eller processmodellen i frågan.".into()
        ));
    }
    if !req.message.to_lowercase().contains(&query.to_lowercase()) {
        return Ok(Err(
            "Jag kunde inte identifiera objektet säkert. Ange dess exakta namn eller UUID.".into(),
        ));
    }
    if let Ok(id) = Uuid::parse_str(query) {
        return Ok(Ok(Source {
            repository_id: repo.clone(),
            kind,
            id: id.to_string(),
            title: String::new(),
        }));
    }
    let mut candidates = search_sources(config, repo, kind, query, tools_used)
        .await
        .map_err(GroundedError::Modelm8)?;
    let exact: Vec<_> = candidates
        .iter()
        .filter(|s| s.title.to_lowercase() == query.to_lowercase())
        .collect();
    if exact.len() == 1 {
        return Ok(Ok(exact[0].clone()));
    }
    if candidates.len() == 1
        && candidates[0]
            .title
            .to_lowercase()
            .contains(&query.to_lowercase())
    {
        return Ok(Ok(candidates.remove(0)));
    }
    if candidates.is_empty() {
        return Ok(Err(format!(
            "Ingen träff för \"{query}\" i de sökta uppgifterna. Sökningen kan vara ofullständig."
        )));
    }
    let options = candidates
        .iter()
        .take(20)
        .map(|s| format!("- {} ({})", s.title, s.id))
        .collect::<Vec<_>>()
        .join("\n");
    let kind_name = match kind {
        SourceKind::Role => "rollens",
        SourceKind::Process => "processmodellens",
    };
    Ok(Err(format!(
        "Jag kan inte välja ett objekt säkert. Ange {kind_name} UUID:\n{options}\nSökresultatet kan vara ofullständigt."
    )))
}

async fn render_model_roles(
    config: &Config,
    source: Source,
    tools_used: &mut Vec<String>,
) -> Result<(String, Source), String> {
    let (_, source) = load_process(config, source, tools_used).await?;
    tools_used.push("get_roles_and_responsibilities".into());
    let result = payload(
        read_modelm8(
            config,
            "get_roles_and_responsibilities",
            json!({
                "repositoryId": source.repository_id, "modelId": source.id
            }),
        )
        .await
        .map_err(|e| e.to_string())?,
    )?;
    let performers = result["performers"]
        .as_array()
        .ok_or("modelM8:s resultat saknar utförare")?;
    let mut seen = std::collections::HashSet::new();
    let mut roles = Vec::new();
    for performer in performers {
        if !required_text(performer, "objectType")?.eq_ignore_ascii_case("role") {
            continue;
        }
        let title = required_text(performer, "title")?;
        let id = performer.get("symbolId").and_then(Value::as_str);
        if let Some(id) = id.filter(|id| Uuid::parse_str(id).is_ok()) {
            if seen.insert(id.to_lowercase()) {
                roles.push(format!("- {title} ({id})"));
            }
        } else {
            roles.push(format!("- {title} (symbol-id saknas)"));
        }
    }
    let details = if roles.is_empty() {
        "Inga roller finns i det returnerade modellunderlaget.".to_string()
    } else {
        roles.join("\n")
    };
    Ok((
        format!(
            "Roller i det returnerade modellunderlaget för {}:\n{details}\nKälla: 2c8-repo {}, modell {}. Underlaget kan vara ofullständigt eller avse en annan version.",
            source.title, source.repository_id, source.id
        ),
        source,
    ))
}

async fn render_role_presence(
    config: &Config,
    source: Source,
    role_query: &str,
    tools_used: &mut Vec<String>,
) -> Result<(String, Source), String> {
    let (_, source) = load_process(config, source, tools_used).await?;
    tools_used.push("get_roles_and_responsibilities".into());
    let result = payload(
        read_modelm8(
            config,
            "get_roles_and_responsibilities",
            json!({
                "repositoryId": source.repository_id, "modelId": source.id
            }),
        )
        .await
        .map_err(|e| e.to_string())?,
    )?;
    let performers = result["performers"]
        .as_array()
        .ok_or("modelM8:s resultat saknar utförare")?;
    let mut ids = std::collections::BTreeSet::new();
    let mut missing_id = false;
    for performer in performers {
        if required_text(performer, "objectType")?.eq_ignore_ascii_case("role")
            && required_text(performer, "title")?.eq_ignore_ascii_case(role_query)
        {
            match performer
                .get("symbolId")
                .and_then(Value::as_str)
                .filter(|id| Uuid::parse_str(id).is_ok())
            {
                Some(id) => {
                    ids.insert(id.to_lowercase());
                }
                None => missing_id = true,
            }
        }
    }
    let details = if ids.is_empty() && !missing_id {
        format!(
            "Ingen roll med namnet \"{role_query}\" finns i modellunderlaget som modelM8 returnerade. Detta utesluter inte att den finns i en annan version eller att underlaget är ofullständigt."
        )
    } else {
        let mut lines = vec![format!("Rollen \"{role_query}\" finns i modellunderlaget:")];
        lines.extend(ids.iter().map(|id| format!("- {role_query} ({id})")));
        if missing_id {
            lines.push("- En förekomst saknar giltigt symbol-id.".into());
        }
        lines.join("\n")
    };
    Ok((
        format!(
            "{details}\nKälla: 2c8-repo {}, modell {} ({}).",
            source.repository_id, source.title, source.id
        ),
        source,
    ))
}

async fn load_process(
    config: &Config,
    mut source: Source,
    tools_used: &mut Vec<String>,
) -> Result<(Value, Source), String> {
    tools_used.push("describe_process".into());
    let result = payload(
        read_modelm8(
            config,
            "describe_process",
            json!({
                "repositoryId": source.repository_id, "modelId": source.id
            }),
        )
        .await
        .map_err(|e| e.to_string())?,
    )?;
    let overview = &result["overview"];
    if required_text(overview, "uuid")? != source.id {
        return Err("modelM8 returnerade en annan modell än den efterfrågade".into());
    }
    let model_type = required_text(overview, "modelType")?.to_lowercase();
    if !["process", "swimlane", "simbane"]
        .iter()
        .any(|kind| model_type.contains(kind))
    {
        return Err("Den valda modellen är inte en processmodell".into());
    }
    source.title = required_text(overview, "title")?.to_string();
    Ok((result, source))
}

pub(crate) async fn render_review(
    config: &Config,
    source: Source,
    tools_used: &mut Vec<String>,
) -> Result<(String, Source), String> {
    let (description, source) = load_process(config, source, tools_used).await?;
    tools_used.push("review_process_model".into());
    let result = payload(
        read_modelm8(
            config,
            "review_process_model",
            json!({"repositoryId": source.repository_id, "modelId": source.id}),
        )
        .await
        .map_err(|e| e.to_string())?,
    )?;
    if !required_text(&result, "modelId")?.eq_ignore_ascii_case(&source.id) {
        return Err("modelM8 returnerade granskning för en annan modell".into());
    }
    let model_kind = required_text(&result, "modelKind")?;
    let kind_name = match model_kind {
        "process" => "processmodell",
        "process-map" => "processkarta",
        "unknown" => return Err("modelM8 kunde inte avgöra modellens granskningsomfattning; granskningen är ofullständig".into()),
        _ => return Err("modelM8 returnerade en okänd modelltyp för granskningen".into()),
    };
    if matches!(
        (description["kind"].as_str(), model_kind),
        (Some("process-map-candidate"), "process") | (Some("activity-process"), "process-map")
    ) {
        return Err("Modellens typ skiljer sig mellan hämtning och granskning; försök igen".into());
    }
    let findings = result["findings"]
        .as_array()
        .ok_or("modelM8:s granskningsresultat saknar fynd")?;
    let mut counts = [0_u64; 3];
    let mut lines = vec![format!("Granskning av {} ({kind_name}):", source.title)];
    for finding in findings {
        let id = required_text(finding, "id")?;
        let severity = required_text(finding, "severity")?;
        let category = required_text(finding, "category")?;
        let message = required_text(finding, "message")?;
        let index = match severity {
            "error" => 0,
            "warning" => 1,
            "info" => 2,
            _ => return Err("modelM8:s fynd har okänd allvarlighetsgrad".into()),
        };
        if !matches!(
            category,
            "methodology" | "layout" | "translation" | "naming"
        ) {
            return Err("modelM8:s fynd har okänd kategori".into());
        }
        counts[index] += 1;
        lines.push(format!("- [{severity}/{category}] {id}: {message}"));
        if let Some(suggestion) = finding.get("suggestion") {
            let suggestion = suggestion
                .as_str()
                .ok_or("modelM8:s fynd har ogiltigt förslag")?;
            if !suggestion.is_empty() {
                lines.push(format!("  Förslag: {suggestion}"));
            }
        }
        for (field, label) in [("titles", "Objekt"), ("vertexIds", "Vertex-id")] {
            if let Some(value) = finding.get(field) {
                let values = value
                    .as_array()
                    .ok_or("modelM8:s fynd har ogiltiga objektreferenser")?;
                let values = values
                    .iter()
                    .map(|v| {
                        v.as_str()
                            .ok_or("modelM8:s fynd har ogiltiga objektreferenser")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                if !values.is_empty() {
                    lines.push(format!("  {label}: {}", values.join(", ")));
                }
            }
        }
    }
    let summary = &result["summary"];
    for (field, count) in ["errorCount", "warningCount", "infoCount"]
        .iter()
        .zip(counts)
    {
        if summary[*field].as_u64() != Some(count) {
            return Err(
                "modelM8:s granskningssammanfattning är ofullständig eller motsägelsefull".into(),
            );
        }
    }
    if summary["ok"].as_bool() != Some(counts[0] == 0)
        || result["ok"].as_bool() != Some(counts[0] == 0)
    {
        return Err("modelM8:s granskningsstatus är ofullständig eller motsägelsefull".into());
    }
    if findings.is_empty() {
        lines.push("Inga fynd rapporterades av de utförda kontrollerna.".into());
    }
    lines.push(format!(
        "Fynd: {} fel, {} varningar, {} information.",
        counts[0], counts[1], counts[2]
    ));
    lines.push(format!(
        "Källa: modelM8 review_process_model, 2c8-repo {}, modell {}. Kontrollerna avser metodik och layout, inte källtrohet eller ett godkännande. Detaljmodeller och särskilt layoutläge har inte angetts; omfattningskontroller för processkartor ingår inte.",
        source.repository_id, source.id
    ));
    Ok((lines.join("\n"), source))
}

async fn render_role_in_process(
    config: &Config,
    role: &Source,
    process: Source,
    tools_used: &mut Vec<String>,
) -> Result<String, String> {
    let (_, process) = load_process(config, process, tools_used).await?;
    tools_used.push("get_roles_and_responsibilities".into());
    let result = payload(
        read_modelm8(
            config,
            "get_roles_and_responsibilities",
            json!({
                "repositoryId": process.repository_id, "modelId": process.id
            }),
        )
        .await
        .map_err(|e| e.to_string())?,
    )?;
    let activities = result["activities"]
        .as_array()
        .ok_or("modelM8:s resultat saknar aktiviteter")?;
    let mut names = Vec::new();
    let mut unresolved = false;
    for activity in activities {
        let responsible = activity["responsible"]
            .as_array()
            .ok_or("modelM8:s resultat saknar aktivitetsansvar")?;
        let mut matched = false;
        for person in responsible {
            match person.get("symbolId").and_then(Value::as_str) {
                Some(id) if Uuid::parse_str(id).is_ok() => {
                    if id.eq_ignore_ascii_case(&role.id) {
                        matched = true;
                    }
                }
                _ => unresolved = true,
            }
        }
        if matched {
            names.push(required_text(activity, "title")?.to_string());
        }
    }
    let mut lines = vec![format!(
        "Roll: {}. Processmodell: {}.",
        role.title, process.title
    )];
    if names.is_empty() {
        lines.push("Inga aktiviteter med RACI-ansvar för rollen hittades i modellens returnerade underlag.".into());
    } else {
        lines.push("Aktiviteter med RACI-ansvar kopplat till rollen:".into());
        lines.extend(names.into_iter().map(|name| format!("- {name}")));
    }
    if unresolved {
        lines.push(
            "Några ansvarslänkar saknar giltigt symbol-id; resultatet kan vara ofullständigt."
                .into(),
        );
    }
    lines.push(format!(
        "Källa: 2c8-repo {}, roll {}, modell {}.",
        process.repository_id, role.id, process.id
    ));
    Ok(lines.join("\n"))
}

/// Whether a model row is a process or swimlane model. A row that does not say its
/// kind is kept.
fn describes_a_process(row: &Value) -> bool {
    row["modelType"].as_str().is_none_or(|kind| {
        let kind = kind.to_lowercase();
        ["process", "swimlane", "simbane"]
            .iter()
            .any(|word| kind.contains(word))
    })
}

async fn render_source(
    config: &Config,
    mut source: Source,
    tools_used: &mut Vec<String>,
) -> Result<(String, Source), String> {
    let repo = &source.repository_id;
    match source.kind {
        SourceKind::Role => {
            tools_used.push("find_symbol_usage".into());
            let result = payload(
                read_modelm8(
                    config,
                    "find_symbol_usage",
                    json!({
                        "repositoryId": repo, "symbolId": source.id, "maxModels": 300
                    }),
                )
                .await
                .map_err(|e| e.to_string())?,
            )?;
            let symbol = &result["symbol"];
            let id = required_text(symbol, "uuid")?;
            if id != source.id {
                return Err("modelM8 returnerade en annan roll än den efterfrågade".into());
            }
            let object_type = required_text(symbol, "objectType")?;
            if !object_type.eq_ignore_ascii_case("role") {
                return Err("Det valda objektet är inte en roll".into());
            }
            source.title = required_text(symbol, "title")?.to_string();
            let scanned = result
                .get("scannedModels")
                .map(|value| {
                    value
                        .as_u64()
                        .ok_or("modelM8:s resultat har ogiltigt antal genomsökta modeller")
                })
                .transpose()?;
            let truncated = result
                .get("truncated")
                .map(|value| {
                    value
                        .as_bool()
                        .ok_or("modelM8:s resultat har ogiltig information om sökbegränsning")
                })
                .transpose()?;
            let usages = result["usages"]
                .as_array()
                .ok_or("modelM8:s resultat saknar rollens modellförekomster")?;
            let mut lines = vec![format!("Roll: {} ({})", source.title, source.id)];
            if usages.is_empty() {
                lines.push("Inga förekomster finns i det returnerade underlaget.".into());
            }
            for usage in usages {
                let model = required_text(usage, "modelTitle")?;
                let model_id = required_text(usage, "modelId")?;
                let activities = usage["responsibleForActivities"]
                    .as_array()
                    .ok_or("modelM8:s resultat saknar aktivitetsansvar")?;
                if activities.is_empty() {
                    lines.push(format!("- {model} ({model_id}): inget aktivitetsansvar i det returnerade underlaget."));
                } else {
                    let names = activities
                        .iter()
                        .map(|a| required_text(a, "title"))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(", ");
                    lines.push(format!("- {model} ({model_id}): ansvarar för {names}."));
                }
            }
            let scanned = scanned.map_or_else(
                || "Antal genomsökta modeller: okänt.".to_string(),
                |count| format!("Genomsökta modeller: {count}."),
            );
            let limitation = match truncated {
                Some(true) => "Sökningen är begränsad och kan vara ofullständig.",
                Some(false) => "Sökningen kan vara ofullständig.",
                None => "Sökningens omfattning är okänd och resultatet kan vara ofullständigt.",
            };
            lines.push(format!(
                "Källa: 2c8-repo {repo}, roll {}. {scanned} {limitation}",
                source.id
            ));
            Ok((lines.join("\n"), source))
        }
        SourceKind::Process => {
            let (result, source) = load_process(config, source, tools_used).await?;
            let summary = required_text(&result, "summaryText")?;
            let note = if result["kind"] == "process-map-candidate" {
                "\nObservera: detta kan vara en processkarta; aktivitetsbeskrivningen kan vara ofullständig."
            } else {
                ""
            };
            Ok((
                format!(
                    "{summary}{note}\nKälla: 2c8-repo {}, modell {} ({}).",
                    source.repository_id, source.title, source.id
                ),
                source,
            ))
        }
    }
}

pub async fn handle_chat(
    config: &Config,
    req: &ChatRequest,
    session_id: &str,
) -> Result<ChatResponse, String> {
    if config.use_llm {
        let client = crate::ollama::OllamaClient::new(config)
            .map_err(|e| e.to_string())?
            .with_thinking(req.reasoning_effort.as_deref());
        handle_chat_with_planner(
            config,
            req,
            session_id,
            &config.ollama_model,
            Some(&client),
            true,
        )
        .await
        .map_err(|error| error.to_string())
    } else {
        handle_chat_with_planner::<crate::ollama::OllamaClient>(
            config,
            req,
            session_id,
            &config.ollama_model,
            None,
            true,
        )
        .await
        .map_err(|error| error.to_string())
    }
}

pub(crate) async fn handle_chat_with_planner<P: LlmProvider>(
    config: &Config,
    req: &ChatRequest,
    session_id: &str,
    model: &str,
    client: Option<&P>,
    include_previous_info: bool,
) -> Result<ChatResponse, GroundedError> {
    let mut tools_used = Vec::new();
    let mut resolved_request = req.clone();
    if Uuid::parse_str(&req.context.repository_id).is_err() {
        tools_used.push("list_repositories".into());
        resolved_request.context.repository_id =
            resolve_repository_id(config, &req.context.repository_id)
                .await
                .map_err(GroundedError::Modelm8)?
                .ok_or_else(|| {
                    GroundedError::Modelm8(format!(
                        "Hittade inte repositoriet: {}",
                        req.context.repository_id
                    ))
                })?;
    }
    let req = &resolved_request;
    let previous = get_session_source(session_id, &req.context.repository_id)?;
    let pending_process = pending_role_process(session_id)?;
    let selection = if !config.use_llm {
        if matches!(
            req.message.trim().to_lowercase().as_str(),
            "lista repon" | "lista repositorier" | "lista repositories"
        ) {
            Some((
                "source_repositories".to_string(),
                String::new(),
                String::new(),
            ))
        } else {
            None
        }
    } else {
        let client = client.ok_or_else(|| {
            GroundedError::Planner(ProviderErrorKind::Unavailable, "Planner unavailable".into())
        })?;
        let models = client
            .list_models()
            .await
            .map_err(|e| GroundedError::Planner(e.kind(), e.to_string()))?;
        if !models.iter().any(|available| available == model) {
            return Err(GroundedError::Planner(
                ProviderErrorKind::Unavailable,
                format!("Modell saknas: {model}"),
            ));
        }
        let previous_info = if include_previous_info {
            previous
                .as_ref()
                .map(|s| format!("Previously verified object: {} ({:?}).", s.title, s.kind))
                .unwrap_or_default()
        } else {
            String::new()
        };
        let messages = vec![
            Message::new(
                "system",
                format!(
                    "Choose exactly one tool to find material in 2c8. Copy the object's name or UUID verbatim from the user's question into query. For an explicit request to review a model, choose source_review. For a question whether a named role is in a named model, choose source_role_in_model, with the model name in query and the role name in role_query, both verbatim from the question. For a list of models, choose source_models. For the roles in a model, choose source_model_roles and give the model name, not a role name. For 'denna modell' (this model) use an empty query. If the question is about what an earlier role (hen, hon or han: they, she or he) does in a named process, choose source_process with the process name as query; the agent uses the earlier role. If a process choice is pending and the user gives a UUID, choose source_process with that UUID. Process choice pending: {pending_process}. For an explicit follow-up question about the previous object, query may be empty. Choose no tool for documents, general knowledge or unclear questions. Do not write a factual answer. {previous_info}"
                ),
            ),
            Message::new("user", req.message.clone()),
        ];
        let response =
            crate::approvals::waiting_for_model(client.send(&messages, &planner_tools()))
                .await
                .map_err(|e| GroundedError::Planner(e.kind(), e.to_string()))?;
        if response.tool_calls.len() == 1 {
            let call = &response.tool_calls[0];
            let args = call.arguments().map_err(|e| {
                GroundedError::Planner(ProviderErrorKind::InvalidResponse, e.to_string())
            })?;
            Some((
                call.function.name.clone(),
                args.get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                args.get("role_query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            ))
        } else {
            None
        }
    };
    let selection = selection.and_then(|(name, query, role_query)| {
        if name == "source_review" && !asks_for_review(&req.message) {
            None
        } else if asks_for_review(&req.message)
            && (name == "source_review" || name == "source_process")
        {
            Some(("source_review".to_string(), query, role_query))
        } else if asks_for_model_roles(&req.message) {
            Some(("source_model_roles".to_string(), query, role_query))
        } else if asks_for_models(&req.message) {
            Some(("source_models".to_string(), query, role_query))
        } else if asks_if_role_is_in_model(&req.message) && name != "source_role_in_model" {
            Some(("source_role_in_model".to_string(), query, String::new()))
        } else {
            Some((name, query, role_query))
        }
    });
    let reply = match selection {
        Some((name, query, _)) if name == "source_review" => {
            let current_reference =
                query.trim().is_empty() && refers_to_current_model(&req.message);
            let selected = if current_reference && req.context.model_id.is_some() {
                let id = req.context.model_id.as_deref().unwrap_or_default();
                match Uuid::parse_str(id) {
                    Ok(id) => Ok(Source {
                        repository_id: req.context.repository_id.clone(),
                        kind: SourceKind::Process,
                        id: id.to_string(),
                        title: String::new(),
                    }),
                    Err(_) => Err(
                        "Aktuell modell har ett ogiltigt UUID. Ange en modell med giltigt UUID."
                            .into(),
                    ),
                }
            } else if current_reference {
                previous
                    .as_ref()
                    .filter(|source| source.kind == SourceKind::Process)
                    .cloned()
                    .ok_or_else(|| {
                        "Ange namnet på processmodellen eller välj en aktuell modell.".to_string()
                    })
            } else {
                select_source(
                    config,
                    req,
                    session_id,
                    SourceKind::Process,
                    &query,
                    &mut tools_used,
                )
                .await?
            };
            match selected {
                Ok(source) => {
                    set_session_source(session_id, None)?;
                    let (reply, source) = render_review(config, source, &mut tools_used)
                        .await
                        .map_err(GroundedError::Modelm8)?;
                    set_session_source(session_id, Some(source))?;
                    reply
                }
                Err(message) => {
                    if !query.trim().is_empty() {
                        set_session_source(session_id, None)?;
                    }
                    message
                }
            }
        }
        Some((name, _, _)) if name == "source_repositories" => {
            set_session_source(session_id, None)?;
            tools_used.push("list_repositories".into());
            let result = read_modelm8(
                config,
                "list_repositories",
                json!({
                    "maxResults": "50", "projection": "SIMPLE"
                }),
            )
            .await
            .map_err(|e| GroundedError::Modelm8(e.to_string()))?;
            format!(
                "{}\nKälla: modelM8, list_repositories.",
                format_repo_list(
                    result.structured.as_ref(),
                    &result.text,
                    &req.context.repository_id
                )
            )
        }
        Some((name, query, _)) if name == "source_models" => {
            let query = query.trim();
            if !query.is_empty() && !req.message.to_lowercase().contains(&query.to_lowercase()) {
                set_session_source(session_id, None)?;
                "Jag kunde inte identifiera modellnamnet säkert. Ange det i frågan.".into()
            } else {
                let models = search_sources(
                    config,
                    &req.context.repository_id,
                    SourceKind::Process,
                    query,
                    &mut tools_used,
                )
                .await
                .map_err(GroundedError::Modelm8)?;
                let details = if models.is_empty() {
                    "Inga processmodeller hittades i det returnerade sökresultatet.".to_string()
                } else {
                    models
                        .iter()
                        .map(|model| format!("- {} ({})", model.title, model.id))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                set_session_source(
                    session_id,
                    if models.len() == 1 {
                        Some(models[0].clone())
                    } else {
                        None
                    },
                )?;
                format!(
                    "Processmodeller:\n{details}\nKälla: 2c8-repo {}. Sökresultatet kan vara ofullständigt.",
                    req.context.repository_id
                )
            }
        }
        Some((name, query, _)) if name == "source_model_roles" => {
            let query = if refers_to_current_model(&req.message)
                && previous
                    .as_ref()
                    .is_some_and(|s| s.kind == SourceKind::Process)
            {
                ""
            } else {
                query.as_str()
            };
            match select_source(
                config,
                req,
                session_id,
                SourceKind::Process,
                query,
                &mut tools_used,
            )
            .await?
            {
                Ok(source) => {
                    let (reply, source) = render_model_roles(config, source, &mut tools_used)
                        .await
                        .map_err(GroundedError::Modelm8)?;
                    set_session_source(session_id, Some(source))?;
                    reply
                }
                Err(message) => {
                    if !query.trim().is_empty() {
                        set_session_source(session_id, None)?;
                    }
                    message
                }
            }
        }
        Some((name, query, role_query)) if name == "source_role_in_model" => {
            let role_query = role_query.trim();
            if role_query.is_empty()
                || query.trim().is_empty()
                || !contains_role_name(&req.message, role_query)
            {
                "Jag kunde inte identifiera både rollen och modellen säkert. Ange rollens namn och modellens namn eller UUID tydligt.".into()
            } else {
                match select_source(
                    config,
                    req,
                    session_id,
                    SourceKind::Process,
                    &query,
                    &mut tools_used,
                )
                .await?
                {
                    Ok(source) => {
                        let (reply, source) =
                            render_role_presence(config, source, role_query, &mut tools_used)
                                .await
                                .map_err(GroundedError::Modelm8)?;
                        set_session_source(session_id, Some(source))?;
                        reply
                    }
                    Err(message) => message,
                }
            }
        }
        Some((name, query, _)) if name == "source_role" || name == "source_process" => {
            let kind = if name == "source_role" {
                SourceKind::Role
            } else {
                SourceKind::Process
            };
            let selection_only = Uuid::parse_str(query.trim()).is_ok()
                && (req.message.trim().eq_ignore_ascii_case(query.trim())
                    || req
                        .message
                        .trim()
                        .eq_ignore_ascii_case(&format!("UUID {}", query.trim())));
            let role_in_process = kind == SourceKind::Process
                && (refers_to_person(&req.message) || (pending_process && selection_only));
            if role_in_process
                && !previous
                    .as_ref()
                    .is_some_and(|s| s.kind == SourceKind::Role)
            {
                let reply = "Vilken roll syftar du på? Ange rollen innan du frågar om dess uppgifter i processen.".to_string();
                append_session_turn(session_id, TurnRole::User, &req.message)?;
                crate::chat_stats::tools(tools_used.len());
                append_session_turn(session_id, TurnRole::Assistant, &reply)?;
                return Ok(ChatResponse {
                    session_id: session_id.into(),
                    reply,
                    tools_used,
                    error: None,
                });
            }
            match select_source(config, req, session_id, kind, &query, &mut tools_used).await? {
                Ok(source) => {
                    if role_in_process {
                        let role = previous.as_ref().expect("role checked above");
                        let reply = render_role_in_process(config, role, source, &mut tools_used)
                            .await
                            .map_err(GroundedError::Modelm8)?;
                        set_session_source(session_id, Some(role.clone()))?;
                        reply
                    } else {
                        let (reply, source) = render_source(config, source, &mut tools_used)
                            .await
                            .map_err(GroundedError::Modelm8)?;
                        set_session_source(session_id, Some(source))?;
                        reply
                    }
                }
                Err(message) => {
                    if role_in_process {
                        set_pending_role_process(session_id, true)?;
                    } else if !query.trim().is_empty() {
                        set_session_source(session_id, None)?;
                    }
                    message
                }
            }
        }
        _ => {
            set_session_source(session_id, None)?;
            if config.use_llm {
                "Jag kan ge källstyrda svar om roller, processmodeller, modellgranskning och repolistor. Ange ett objekt i 2c8; jag kan inte besvara frågan med generell kunskap.".into()
            } else {
                "Källstyrda frågor om roller och processmodeller kräver USE_LLM=true. Jag kan inte besvara frågan med generell kunskap.".into()
            }
        }
    };
    append_session_turn(session_id, TurnRole::User, &req.message)?;
    crate::chat_stats::tools(tools_used.len());
    append_session_turn(session_id, TurnRole::Assistant, &reply)?;
    Ok(ChatResponse {
        session_id: session_id.into(),
        reply,
        tools_used,
        error: None,
    })
}
