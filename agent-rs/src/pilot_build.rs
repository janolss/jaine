//! JAIne builds the pilot itself: it turns the G1 process cards into detail models in 2c8,
//! places them on an overview, reads every model back and confirms the translations.
//! The person only approves the result afterwards.
//!
//! The chain talks to 2c8 through [`ModelTools`], so the same code runs against the real
//! modelM8 (recorded in the run like a chat call) and against a fake in the unit tests.

use serde_json::{Value, json};

use crate::g2_smoke::ModelTools;

/// What a process card says, as far as it can be modelled.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Card {
    pub steps: Vec<String>,
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

fn clean(item: &str) -> String {
    item.trim().trim_matches(|c| c == '*' || c == '`' || c == '.' || c == ';').trim().to_owned()
}

/// A step in a source document can be a whole sentence. A model title is a short infinitive
/// phrase: drop parentheses, stop at the first comma and keep it under 70 characters.
fn short_title(text: &str) -> String {
    let mut plain = String::new();
    let mut depth = 0;
    for c in text.chars() {
        match c {
            '(' => depth += 1,
            ')' if depth > 0 => depth -= 1,
            _ if depth == 0 => plain.push(c),
            _ => {}
        }
    }
    let first = plain.split(',').next().unwrap_or(&plain).split_whitespace().collect::<Vec<_>>().join(" ");
    if first.chars().count() <= 70 {
        return first;
    }
    let mut out = String::new();
    for word in first.split(' ') {
        if out.chars().count() + word.chars().count() + 1 > 70 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn list(rest: &str) -> Vec<String> {
    rest.split(';')
        .map(clean)
        .filter(|item| !item.is_empty() && !item.to_lowercase().starts_with("ingen"))
        .collect()
}

/// Reads the card format the G1 analysis writes (`Steg:`, `Affärsobjekt in:` and `ut:`).
pub(crate) fn parse_card(text: &str) -> Card {
    let mut card = Card::default();
    let mut in_steps = false;
    for line in text.lines() {
        let line = line.trim();
        let lower = line.to_lowercase();
        if lower.starts_with("steg:") {
            in_steps = true;
            continue;
        }
        if let Some(rest) = lower.strip_prefix("affärsobjekt in:") {
            in_steps = false;
            card.inputs = list(&line[line.len() - rest.len()..]);
            continue;
        }
        if let Some(rest) = lower.strip_prefix("affärsobjekt ut:") {
            in_steps = false;
            card.outputs = list(&line[line.len() - rest.len()..]);
            continue;
        }
        if in_steps {
            let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit()).trim_start_matches(['.', ')']).trim();
            if numbered.len() != line.len() && !numbered.is_empty() {
                let title = numbered.split(['—', '–']).next().unwrap_or(numbered);
                let title = short_title(&clean(title));
                if !title.is_empty() {
                    card.steps.push(title);
                }
            } else if !line.is_empty() {
                in_steps = false;
            }
        }
    }
    card
}

/// The prefixed text modelM8 turns into a model: input, then every activity with its result.
/// The last activity delivers the card's output; earlier activities deliver a named result.
pub(crate) fn prefixed_text(card: &Card, handoff_in: Option<&str>, handoff_out: Option<&str>) -> Option<String> {
    let first = card.steps.first()?;
    let input = handoff_in
        .map(str::to_owned)
        .or_else(|| card.inputs.first().cloned())
        .unwrap_or_else(|| format!("Underlag till {}", first.to_lowercase()));
    let mut lines = vec![format!("Business object: {input}")];
    for (index, step) in card.steps.iter().enumerate() {
        lines.push(format!("Activity: {step}"));
        let result = if index + 1 == card.steps.len() {
            handoff_out
                .map(str::to_owned)
                .or_else(|| card.outputs.first().cloned())
                .unwrap_or_else(|| format!("Resultat av {}", step.to_lowercase()))
        } else {
            format!("Resultat av {}", step.to_lowercase())
        };
        lines.push(format!("Output: {result}"));
    }
    Some(lines.join("\n"))
}

pub(crate) struct PilotInput {
    pub repository_id: String,
    pub language_id: String,
    pub language_ids: Vec<String>,
    pub overview_title: String,
    /// Process title and card text, in the order they are built (producers first).
    pub cards: Vec<(String, String)>,
    /// Handovers `(business object, producer process, consumer process)`: the producer ends in
    /// the object and the consumer starts with the very same symbol.
    pub handoffs: Vec<(String, String, String)>,
}

#[derive(Debug, Default)]
pub(crate) struct PilotBuilt {
    pub detail_model_ids: Vec<String>,
    pub overview_model_id: Option<String>,
    pub steps: Vec<String>,
    /// Cards that could not be built, with the reason, for the person to see.
    pub skipped: Vec<String>,
}

fn id_at(value: &Value, keys: &[&[&str]]) -> Option<String> {
    keys.iter().find_map(|path| {
        let mut current = value;
        for key in *path {
            current = current.get(*key)?;
        }
        current.as_str().map(str::to_owned)
    })
}

pub(crate) async fn build<T: ModelTools>(tools: &T, input: &PilotInput) -> Result<PilotBuilt, String> {
    let mut built = PilotBuilt::default();
    let mut shared: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for (title, text) in &input.cards {
        let card = parse_card(text);
        let key = |s: &str| s.trim().to_lowercase();
        let handoff_in = input.handoffs.iter().find(|h| key(&h.2) == key(title)).map(|h| h.0.as_str());
        let handoff_out = input.handoffs.iter().find(|h| key(&h.1) == key(title)).map(|h| h.0.as_str());
        let Some(prefixed) = prefixed_text(&card, handoff_in, handoff_out) else {
            built.skipped.push(format!("{title}: kortet saknar steg."));
            continue;
        };
        let mut proposal = tools
            .call("propose_model_from_text", json!({"text": prefixed}))
            .await
            .map_err(|e| format!("{title}: modellförslaget misslyckades: {e}"))?;
        proposal["title"] = json!(title);
        proposal["processTitle"] = json!(title);
        let hints: serde_json::Map<String, Value> = shared.iter().map(|(t, id)| (t.clone(), json!(id))).collect();
        let applied = tools
            .call(
                "apply_model_proposal",
                json!({"repositoryId": input.repository_id, "languageId": input.language_id,
                    "proposal": proposal, "reuseHints": hints}),
            )
            .await
            .map_err(|e| format!("{title}: modellen kunde inte skapas: {e}"))?;
        for placed in applied["data"]["placed"].as_array().into_iter().flatten() {
            if let (Some(t), Some(id)) = (placed["title"].as_str(), placed["symbolId"].as_str()) {
                if input.handoffs.iter().any(|h| key(&h.0) == key(t)) {
                    shared.entry(t.to_owned()).or_insert_with(|| id.to_owned());
                }
            }
        }
        let model_id = id_at(&applied, &[&["data", "modelId"], &["data", "uuid"]])
            .ok_or_else(|| format!("{title}: modellen skapades men dess ID kunde inte läsas."))?;
        // Read back: the model must exist and have content before it counts.
        let overview = tools
            .call("get_process_overview", json!({"repositoryId": input.repository_id, "modelId": model_id}))
            .await
            .map_err(|e| format!("{title}: modellen kunde inte läsas tillbaka: {e}"))?;
        if overview["data"]["vertexCount"].as_u64().unwrap_or(0) == 0 {
            return Err(format!("{title}: modellen blev tom i 2c8."));
        }
        built.steps.push(format!("Modellen \"{title}\" skapades och lästes tillbaka."));
        built.detail_model_ids.push(model_id);
    }
    if built.detail_model_ids.is_empty() {
        return Err("Inget processkort gick att bygga en modell av.".into());
    }
    if built.detail_model_ids.len() > 1 {
        let mut args = json!({
            "repositoryId": input.repository_id, "languageId": input.language_id,
            "title": input.overview_title, "detailModelIds": built.detail_model_ids,
        });
        let map = match tools.call("create_process_map", args.clone()).await {
            Ok(map) => map,
            Err(error) if error.contains("peerRows") => {
                // Processes without a shared business object sit in rows of their own.
                args["layout"] = json!({"mode": "peerRows"});
                tools.call("create_process_map", args).await.map_err(|e| format!("Översikten kunde inte skapas: {e}"))?
            }
            Err(error) => return Err(format!("Översikten kunde inte skapas: {error}")),
        };
        let overview = id_at(&map, &[&["data", "modelId"], &["data", "uuid"]])
            .ok_or("Översikten skapades men dess ID kunde inte läsas.")?;
        // The workflow counts a created model only after it has been read back.
        let back = tools
            .call("get_process_overview", json!({"repositoryId": input.repository_id, "modelId": overview}))
            .await
            .map_err(|e| format!("Översikten kunde inte läsas tillbaka: {e}"))?;
        if back["data"]["vertexCount"].as_u64().unwrap_or(0) == 0 {
            return Err("Översikten blev tom i 2c8.".into());
        }
        built.steps.push(format!("Översikten \"{}\" skapades och lästes tillbaka.", input.overview_title));
        built.overview_model_id = Some(overview);
    }
    for language in &input.language_ids {
        tools
            .call("confirm_translations", json!({"repositoryId": input.repository_id, "languageId": language}))
            .await
            .map_err(|e| format!("Översättningarna kunde inte bekräftas: {e}"))?;
    }
    built.steps.push("Titlarna markerades som översatta för alla språk.".into());
    Ok(built)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_steps_become_short_titles() {
        assert_eq!(
            short_title("Följa upp leveransen regelbundet (fortsatt alignment, transparens), frågor, risker"),
            "Följa upp leveransen regelbundet"
        );
        assert!(short_title(&"ord ".repeat(60)).chars().count() <= 70);
    }

    #[test]
    fn a_card_becomes_prefixed_text_with_input_activities_and_output() {
        let card = parse_card(
            "Syfte: Fakturera.\nSteg:\n1. Förbereda fakturaunderlag — Ekonomi\n2. Utfärda kundfaktura — Ekonomi\n\
             Roller: Ekonomi = ansvarig\nAffärsobjekt in: Godkänd tidrapport\nAffärsobjekt ut: Utfärdad faktura; Kopia\nVägval: x → y",
        );
        assert_eq!(card.steps, ["Förbereda fakturaunderlag", "Utfärda kundfaktura"]);
        assert_eq!(card.inputs, ["Godkänd tidrapport"]);
        assert_eq!(card.outputs, ["Utfärdad faktura", "Kopia"]);
        assert_eq!(
            prefixed_text(&card, None, None).unwrap(),
            "Business object: Godkänd tidrapport\nActivity: Förbereda fakturaunderlag\nOutput: Resultat av förbereda fakturaunderlag\n\
             Activity: Utfärda kundfaktura\nOutput: Utfärdad faktura"
        );
        assert!(prefixed_text(&parse_card("Syfte: inget"), None, None).is_none());
    }

    /// Needs a running modelM8 through the node bridge and an empty, locked-for-writing repository.
    #[tokio::test]
    #[ignore]
    async fn live_pilot_build_against_a_real_modelm8() {
        use tokio::process::Command;
        let script = std::env::var("JAINE_LIVE_BRIDGE").expect("JAINE_LIVE_BRIDGE");
        let repository = std::env::var("JAINE_LIVE_REPOSITORY").expect("JAINE_LIVE_REPOSITORY");
        let language = std::env::var("JAINE_LIVE_LANGUAGE").expect("JAINE_LIVE_LANGUAGE");
        let mut child = Command::new("node").arg(script)
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let bridge = crate::g2_smoke::bridge::Bridge {
            io: tokio::sync::Mutex::new((child.stdin.take().unwrap(), tokio::io::BufReader::new(child.stdout.take().unwrap()))),
        };
        bridge.call("lock_write_repository", json!({"repositoryId": repository})).await.unwrap();
        let input = PilotInput {
            repository_id: repository, language_id: language.clone(), language_ids: vec![language],
            overview_title: "Pilot – Ekonomi".into(),
            handoffs: vec![("Utfärdad faktura".into(), "Fakturera tid".into(), "Betala leverantör".into())],
            cards: vec![
                ("Fakturera tid".into(), "Steg:\n1. Förbereda fakturaunderlag — Ekonomi\n2. Utfärda kundfaktura — Ekonomi\nAffärsobjekt in: Godkänd tidrapport\nAffärsobjekt ut: Utfärdad faktura".into()),
                ("Betala leverantör".into(), "Steg:\n1. Attestera faktura — Chef\n2. Betala faktura — Ekonomi\nAffärsobjekt in: Leverantörsfaktura\nAffärsobjekt ut: Betald faktura".into()),
            ],
        };
        let built = build(&bridge, &input).await;
        println!("{built:#?}");
        let built = built.unwrap();
        assert_eq!(built.detail_model_ids.len(), 2);
        assert!(built.overview_model_id.is_some());
        let verified = bridge
            .call("verify_handoffs", json!({"repositoryId": input.repository_id, "autoDiscover": {"modelIds": built.detail_model_ids}}))
            .await
            .unwrap();
        println!("VERIFY {verified}");
        assert_eq!(verified["data"]["allPass"], true, "{verified}");
    }
}
