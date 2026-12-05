//! Designs detail processes from a source document, for any organisation.
//!
//! The model reads the document and writes processes in the prefixed-text format modelM8 turns
//! into models, following the method in `method.rs`. modelM8 checks every block with
//! `propose_model_from_text`; what it or the method objects to goes back to the model as a list of
//! problems, so the person never has to repair anything. Nothing here knows a company, a standard
//! or a document by name.

use axum::body::Bytes;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::{
    AppState,
    analysis_job::{error_text, internal_headers, read_json},
    g2_smoke::ModelTools,
    method::{BLOCK_FORMAT, METHOD},
};

const MAX_ATTEMPTS: usize = 3;

/// One question to the chosen model in a session of its own.
pub(crate) struct Ask<'a> {
    pub state: &'a Arc<AppState>,
    pub provider: &'a str,
    pub model: &'a str,
    pub repository_id: &'a str,
    pub effort: Option<&'a str>,
}

impl Ask<'_> {
    pub(crate) async fn ask(&self, message: String) -> Result<String, String> {
        self.ask_parts(vec![message]).await
    }

    /// One exchange for the work on a document: a system message, the turns so far (user, assistant,
    /// user, …) and the new message. It does not go through a chat session, so the chat's limits on
    /// turns and message size do not apply; the model sees all of it.
    pub(crate) async fn converse(&self, system: &str, history: &[String], message: &str) -> Result<String, String> {
        let timeout = std::time::Duration::from_millis(self.state.config.ollama_timeout_ms) + std::time::Duration::from_secs(60);
        let answered = if self.provider.starts_with("copilot") {
            let config = self
                .state
                .config
                .copilot
                .clone()
                .ok_or("Copilot är inte aktiverat")?
                .with_model_and_pat(self.model, None)
                .with_reasoning_effort(self.effort);
            let turns = history
                .iter()
                .enumerate()
                .map(|(i, content)| crate::sessions::ChatTurn {
                    role: if i % 2 == 0 { crate::sessions::TurnRole::User } else { crate::sessions::TurnRole::Assistant },
                    content: content.clone(),
                })
                .collect();
            tokio::time::timeout(timeout, crate::copilot::converse(config, system.to_owned(), turns, message.to_owned())).await
        } else {
            let mut config = self.state.config.clone();
            config.ollama_model = self.model.to_owned();
            let client = crate::ollama::OllamaClient::new(&config).map_err(|e| e.to_string())?.with_thinking(self.effort);
            let turns: Vec<crate::provider::Message> = history
                .iter()
                .enumerate()
                .map(|(i, content)| crate::provider::Message::new(if i % 2 == 0 { "user" } else { "assistant" }, content.clone()))
                .collect();
            tokio::time::timeout(timeout, async { client.converse(system, &turns, message).await.map_err(|e| e.to_string()) }).await
        };
        let reply = answered.map_err(|_| "Modellen svarade inte i tid.".to_owned())??;
        crate::debuglog::log(
            "design.converse",
            json!({"systemChars": system.chars().count(), "turns": history.len(), "messageChars": message.chars().count(), "replyChars": reply.chars().count()}),
        );
        if reply.trim().is_empty() {
            return Err("Modellen svarade tomt.".into());
        }
        Ok(reply)
    }

    /// Sends the messages in order in one session; the reply to the last one is returned.
    pub(crate) async fn ask_parts(&self, messages: Vec<String>) -> Result<String, String> {
        let body = json!({
            "repositoryId": self.repository_id, "provider": self.provider, "model": self.model, "authMode": "server",
        });
        let (status, value) = read_json(
            crate::create_provider_session(
                axum::extract::State(self.state.clone()),
                internal_headers(self.state),
                Bytes::from(body.to_string()),
            )
            .await,
        )
        .await;
        let session_id = match value["sessionId"].as_str() {
            Some(id) if status.is_success() => id.to_owned(),
            _ => return Err(format!("Sessionen kunde inte startas: {}", error_text(&value, "okänt fel"))),
        };
        let mut reply = String::new();
        let total = messages.len();
        for (index, message) in messages.into_iter().enumerate() {
            crate::debuglog::log("design.ask", json!({"part": index + 1, "of": total, "chars": message.chars().count()}));
            let chat = json!({
                "sessionId": session_id, "message": message, "context": {"repositoryId": self.repository_id},
                "expectedProvider": self.provider, "interactiveApproval": false,
            });
            let mut chat = chat;
            if let Some(effort) = self.effort {
                chat["reasoningEffort"] = json!(effort);
            }
            let answered = tokio::time::timeout(
                std::time::Duration::from_millis(self.state.config.ollama_timeout_ms) + std::time::Duration::from_secs(60),
                crate::chat_handler(
                    axum::extract::State(self.state.clone()),
                    internal_headers(self.state),
                    Bytes::from(chat.to_string()),
                ),
            )
            .await
            .map_err(|_| format!("Modellen svarade inte i tid (del {} av {total}).", index + 1))?;
            let (status, value) = read_json(answered).await;
            crate::debuglog::log("design.answer", json!({"part": index + 1, "status": status.as_u16(), "reply": value["reply"], "error": value["error"], "toolsUsed": value["toolsUsed"]}));
            if let Some(error) = value["error"].as_str().filter(|e| !e.is_empty()) {
                return Err(error.to_owned());
            }
            if !status.is_success() {
                return Err(format!("Chatten svarade {status}"));
            }
            reply = value["reply"].as_str().unwrap_or_default().to_owned();
        }
        Ok(reply)
    }
}

/// A designed detail process: what modelM8 builds from, and what the model description needs.
#[derive(Clone, Debug)]
pub(crate) struct Design {
    pub title: String,
    pub purpose: String,
    pub source: String,
    /// The prefixed text, without the `Syfte:` and `Källa:` lines.
    pub text: String,
    /// modelM8's proposal for the text, as returned.
    pub proposal: Value,
    /// Things the person should know: soft problems the model did not manage to remove.
    pub notes: Vec<String>,
}

pub(crate) struct DesignArgs<'a> {
    pub entry_title: &'a str,
    pub file: &'a str,
    pub source_text: &'a str,
    /// The G1 card, as a hint of what the earlier analysis found. May be thin or wrong.
    pub card_hint: Option<&'a str>,
    pub language_name: &'a str,
    /// Business objects this document's process must end with (handed over to another process).
    pub hands_over: Vec<String>,
    /// Business objects this document's process must start from (received from another process).
    pub receives: Vec<String>,
    /// Only the process that takes part in the handover, at most one.
    pub only_handover: bool,
    /// modelM8's own advice, fetched when the design starts.
    pub guidance: String,
    /// What the business asked to have corrected when it rejected an earlier version. Empty at first build.
    pub corrections: String,
}

#[derive(Default)]
struct Raw {
    title: String,
    purpose: String,
    source: String,
    text: String,
    /// What the source does not say, as the model reported it outside the block.
    gaps: Vec<String>,
}

fn parse_blocks(reply: &str) -> Vec<Raw> {
    let mut blocks = Vec::new();
    for part in reply.split("\n=====") {
        let mut title = String::new();
        let (mut purpose, mut source) = (String::new(), String::new());
        let mut lines = Vec::new();
        let mut gaps = Vec::new();
        for line in part.lines() {
            let line = line.trim().trim_start_matches(['*', '`', '-', ' ']).trim_end_matches(['*', '`']);
            if line.is_empty() || line.starts_with("=====") || line.starts_with("```") {
                continue;
            }
            let lower = line.to_lowercase();
            if let Some(rest) = lower.strip_prefix("syfte:") {
                purpose = line[line.len() - rest.len()..].trim().to_owned();
            } else if let Some(rest) = lower.strip_prefix("källa:") {
                source = line[line.len() - rest.len()..].trim().to_owned();
            } else if let Some(rest) = lower.strip_prefix("luckor:").or_else(|| lower.strip_prefix("lucka:")) {
                let gap = line[line.len() - rest.len()..].trim();
                if !gap.is_empty() {
                    gaps.push(gap.to_owned());
                }
            } else {
                if let Some(rest) = lower.strip_prefix("process:") {
                    title = line[line.len() - rest.len()..].trim().to_owned();
                }
                lines.push(line.to_owned());
            }
        }
        let has_activity = lines.iter().any(|l| l.to_lowercase().starts_with("aktivitet:"));
        if !title.is_empty() && has_activity {
            blocks.push(Raw { title, purpose, source, text: lines.join("\n"), gaps });
        }
    }
    blocks
}

fn proposal_body(value: &Value) -> &Value {
    if value["data"].is_object() { &value["data"] } else { value }
}

/// One failed modelM8 check as modelM8 words it: the rule id and the hint, unchanged. The same line goes to the
/// model in the correction loop and to the person in the step views.
fn finding(check: &Value) -> Option<String> {
    if check["pass"] != false {
        return None;
    }
    let title = check["title"].as_str().unwrap_or("?");
    let hint = check["hint"].as_str().unwrap_or("namngivningen följer inte metoden");
    Some(match check["rule"].as_str() {
        Some(rule) => format!("[{rule}] \"{title}\": {hint}"),
        None => format!("\"{title}\": {hint}"),
    })
}

/// What is wrong with a block, in words the model can act on. `hard` problems stop the process.
fn problems(raw: &Raw, proposal: &Value) -> (Vec<String>, Vec<String>) {
    let body = proposal_body(proposal);
    let (mut hard, mut soft) = (Vec::new(), Vec::new());
    for hint in body["repairHints"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        hard.push(hint.to_owned());
    }
    let chain = body["chain"].as_array().cloned().unwrap_or_default();
    if chain.is_empty() {
        hard.push("Förslaget fick ingen kedja av aktiviteter och affärsobjekt.".into());
    }
    soft.extend(body["namingChecks"].as_array().into_iter().flatten().filter_map(finding));
    if raw.text.to_lowercase().contains("resultat av ") {
        soft.push("Skriv namngivna resultat, inte \"Resultat av …\".".into());
    }
    (hard, soft)
}

/// modelM8's advisories (for instance a level of detail that may be too high). They are shown to the
/// person as modelM8 words them and never make the model rewrite anything.
fn advisories(proposal: &Value) -> Vec<String> {
    proposal_body(proposal)["advisories"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let hint = item["hint"].as_str()?.trim();
            let rule = item["rule"].as_str().unwrap_or_default();
            (!hint.is_empty()).then(|| if rule.is_empty() { hint.to_owned() } else { format!("[{rule}] {hint}") })
        })
        .collect()
}

/// The document in parts and then the task: no single message may pass the 8 000 character limit.
/// modelM8's own guidance for the object types a process uses, read when the design starts so it
/// follows whatever the connected modelM8 says. Only the advice is kept, not the metadata.
async fn modelm8_guidance<T: ModelTools>(tools: &T) -> String {
    let mut out = String::new();
    for topic in ["naming", "business-objects", "activity", "gateways"] {
        let Ok(value) = tools.call("get_methodology", json!({"topic": topic})).await else { continue };
        let mut lines = Vec::new();
        collect_advice(&value, &mut lines);
        if !lines.is_empty() {
            out.push_str(&format!("modelM8 om {topic}:\n"));
            for line in lines.into_iter().take(8) {
                out.push_str(&format!("- {}\n", line.chars().take(260).collect::<String>().replace('\n', " ")));
            }
        }
    }
    out.chars().take(3500).collect()
}

fn collect_advice(value: &Value, lines: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                match (key.as_str(), inner) {
                    ("hint" | "naming" | "summary" | "usage", Value::String(text)) => lines.push(text.trim().to_owned()),
                    ("guidance" | "modelingGuidance" | "antiPatterns" | "goodExamples", Value::Array(items)) => {
                        for item in items {
                            if let Value::String(text) = item {
                                lines.push(text.trim().to_owned());
                            }
                        }
                    }
                    ("sources" | "regex" | "swedishInfinitiveExamples" | "aliases", _) => {}
                    (_, Value::Object(_) | Value::Array(_)) => collect_advice(inner, lines),
                    _ => {}
                }
            }
        }
        Value::Array(items) => items.iter().for_each(|item| collect_advice(item, lines)),
        _ => {}
    }
}

/// Separates the parts of modelM8's `document-to-model` method inside `DesignArgs::guidance`.
const PART_SEP: &str = "\n\u{1f}\n";

/// modelM8's own method package for turning a document into a model: `get_methodology('document-to-model')`
/// answers with `parts[]`, plain text in reading order, each short enough for one message. They are
/// given to the model as they are. Empty when this modelM8 has no such package.
async fn modelm8_method_parts<T: ModelTools>(tools: &T) -> String {
    let Ok(value) = tools.call("get_methodology", json!({"topic": "document-to-model", "compact": true})).await else { return String::new() };
    let body = if value["data"]["parts"].is_array() { &value["data"] } else { &value };
    let parts: Vec<&str> = body["parts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .filter(|text| !text.trim().is_empty())
        .collect();
    parts.join(PART_SEP)
}

/// What one source may hold. A longer one is stopped with a message, never cut without saying so.
const MAX_SOURCE_CHARS: usize = 200_000;
/// A work unit is a section of the document of 2 500–5 000 characters. Measured as the size that
/// gives the best coverage: a whole document gives fewer processes than its sections do.
const UNIT_CHARS: usize = 5000;
const UNIT_MIN_CHARS: usize = 2500;
/// The system message holds modelM8's method; this is far more than the compact package needs.
const MAX_SYSTEM_CHARS: usize = 60_000;

/// What stays the same for every unit of a document: modelM8's method unchanged, what JAIne adds,
/// and the shape of an answer. It comes first and does not vary, so a provider can reuse it.
fn system_message(args: &DesignArgs) -> Result<String, String> {
    let method = args.guidance.split(PART_SEP).collect::<Vec<_>>().join("\n\n");
    let system = format!(
        "Du omvandlar ett källdokument till processblock åt modelM8. Anropa inga verktyg.\n\n{method}\n\n{METHOD}\n{BLOCK_FORMAT}\n\
Svara bara med blocken. Skriv inga lucknoteringar som rader i blocken: utelämna det källan inte säger. Det du inte kunde ta ur källan \
rapporterar du efter sista blocket, en rad per lucka som börjar med `Luckor:`."
    );
    let size = system.chars().count();
    if size > MAX_SYSTEM_CHARS {
        return Err(format!("Metoden från modelM8 är för lång ({size} tecken, högst {MAX_SYSTEM_CHARS})."));
    }
    Ok(system)
}

/// Whether a line looks like the heading of a section.
fn is_heading(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('#')
        || (line.chars().count() <= 80
            && line.split_whitespace().count() <= 10
            && !line.ends_with(['.', ':', ';', ',']))
}

/// The document cut into sections of 2 500–5 000 characters: at a heading when one comes once a
/// section is long enough, otherwise at a line. Nothing is dropped.
fn split_units(text: &str) -> Vec<String> {
    let mut units: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut size = 0usize;
    let mut previous_blank = true;
    for line in text.lines() {
        let blank = line.trim().is_empty();
        let length = line.chars().count() + 1;
        let heading = !blank && previous_blank && is_heading(line);
        if size > 0 && ((heading && size >= UNIT_MIN_CHARS) || size + length > UNIT_CHARS) {
            units.push(std::mem::take(&mut current));
            size = 0;
        }
        if length > UNIT_CHARS {
            // One line longer than a unit: cut it, so no unit passes the limit.
            let chars: Vec<char> = line.chars().collect();
            for piece in chars.chunks(UNIT_CHARS) {
                units.push(piece.iter().collect());
            }
        } else {
            current.push_str(line);
            current.push('\n');
            size += length;
        }
        previous_blank = blank;
    }
    if !current.trim().is_empty() {
        units.push(current);
    }
    // A short rest belongs to the section before it.
    if let [.., before, last] = units.as_slice() {
        if last.chars().count() < 500 && before.chars().count() + last.chars().count() <= UNIT_CHARS {
            let rest = units.pop().unwrap_or_default();
            if let Some(last) = units.last_mut() {
                last.push_str(&rest);
            }
        }
    }
    units.into_iter().filter(|unit| !unit.trim().is_empty()).collect()
}

/// The task for one section of the document.
fn unit_message(args: &DesignArgs, unit: &str, index: usize, total: usize, earlier: &[Design]) -> String {
    let mode = if args.only_handover {
        "Utforma bara den detaljprocess som deltar i överlämningen nedan, och bara om den finns i den här delen (högst ett block)."
    } else {
        "Utforma alla detaljprocesser som den här delen beskriver."
    };
    let mut notes = String::new();
    for bo in &args.hands_over {
        notes.push_str(&format!(
            "- Lämnar en process i den här delen över affärsobjektet `{bo}`: skriv exakt `Output: {bo}` som slutresultat.\n"
        ));
    }
    for bo in &args.receives {
        notes.push_str(&format!(
            "- Tar en process i den här delen emot affärsobjektet `{bo}`: skriv exakt `Input: {bo}` som start.\n"
        ));
    }
    if !args.corrections.trim().is_empty() {
        notes.push_str(&format!(
            "- Verksamheten avslog förra versionen med denna kommentar. Rätta det den pekar på, ändra inget annat i onödan:\n  {}\n",
            args.corrections.trim().chars().take(1200).collect::<String>().replace('\n', " ")
        ));
    }
    let hint = args
        .card_hint
        .map(|card| {
            let card: String = card.chars().take(1200).collect();
            format!("\nEtt tidigare processkort för hela dokumentet (hjälp; det kan vara ofullständigt eller fel, källan gäller):\n{card}\n")
        })
        .unwrap_or_default();
    let before = earlier_context(earlier);
    format!(
        "Källdokument: {title} ({file}) — del {index} av {total}.\n\
Uppgift: utforma processmodeller av just den här delen, enligt metoden. {mode} En del som inte beskriver någon process ger inga block. \
Skriv titlar på processer, aktiviteter och affärsobjekt på {lang}; roller och systemnamn behåller du som i källan.\n{notes}{hint}{before}\n\
--- DEL {index} ---\n{unit}",
        title = args.entry_title,
        file = args.file,
        lang = args.language_name,
    )
}

/// What the earlier sections made, so that a process the document continues is kept together
/// instead of cut where the section ends.
fn earlier_context(earlier: &[Design]) -> String {
    let Some(last) = earlier.last() else { return String::new() };
    let titles: Vec<&str> = earlier.iter().map(|d| d.title.as_str()).collect();
    format!(
        "\nProcesser från tidigare delar: {}.\n\
Ett dokument kan beskriva en process över flera delar. Fortsätter den här delen en av dem: skriv HELA blocket igen med exakt samma titel, \
de tidigare aktiviteterna oförändrade och de nya tillagda efter dem. Gör ingen ny process av en fortsättning. Börjar delen en ny process, skriv ett nytt block.\n\
Senaste processen hittills, som oftast är den som fortsätter:\n{}\n",
        titles.join("; "),
        last.text
    )
}

fn has_line(text: &str, prefix: &str, value: &str) -> bool {
    text.lines().any(|line| {
        let lower = line.trim().to_lowercase();
        lower.strip_prefix(prefix).is_some_and(|rest| rest.trim().trim_matches('`') == value.to_lowercase())
    })
}

fn handover_unmet(args: &DesignArgs, designs: &[Design]) -> Vec<String> {
    let mut unmet = Vec::new();
    for bo in &args.hands_over {
        if !designs.iter().any(|d| has_line(&d.text, "output:", bo)) {
            unmet.push(format!("Ingen process slutar med `Output: {bo}`."));
        }
    }
    for bo in &args.receives {
        if !designs.iter().any(|d| has_line(&d.text, "input:", bo)) {
            unmet.push(format!("Ingen process börjar med `Input: {bo}`."));
        }
    }
    unmet
}

fn last_value(text: &str, prefix: &str) -> Option<String> {
    text.lines().rev().find_map(|line| {
        let t = line.trim();
        t.get(..prefix.len())
            .filter(|head| head.eq_ignore_ascii_case(prefix))
            .map(|_| t[prefix.len()..].split(" — ").next().unwrap_or("").trim().trim_matches('`').to_owned())
            .filter(|v| !v.is_empty())
    })
}

/// Processes cut from one document follow each other: what one ends with, the next starts with, as
/// the very same business object. The model words them differently, so the next process takes
/// over the name of the result before it. modelM8 checks the changed block again; if it objects
/// the block stays as it was.
async fn align_chain<T: ModelTools>(tools: &T, designs: &mut [Design], language: &str) {
    for i in 1..designs.len() {
        let Some(previous) = last_value(&designs[i - 1].text, "output:") else { continue };
        let current = &designs[i];
        let Some(start) = current.text.lines().position(|l| l.trim().to_lowercase().starts_with("input:")) else { continue };
        let same = current.text.lines().nth(start).is_some_and(|l| {
            l.trim()[6..].split(" — ").next().unwrap_or("").trim().trim_matches('`').eq_ignore_ascii_case(&previous)
        });
        if same {
            continue;
        }
        let text: String = current
            .text
            .lines()
            .enumerate()
            .map(|(n, l)| if n == start { format!("Input: {previous}") } else { l.to_owned() })
            .collect::<Vec<_>>()
            .join("\n");
        let Ok(proposal) = tools.call("propose_model_from_text", json!({"text": text, "language": language})).await else { continue };
        let raw = Raw { title: current.title.clone(), purpose: current.purpose.clone(), source: current.source.clone(), text: text.clone(), ..Raw::default() };
        if problems(&raw, &proposal).0.is_empty() {
            designs[i].text = text;
            designs[i].proposal = proposal;
        }
    }
}

/// The version of the method a design was made under: a hash of what modelM8 says about naming,
/// business objects and documents. A design made under other advice is made again. Empty when
/// modelM8 cannot be asked, which matches nothing.
pub(crate) async fn method_version<T: ModelTools>(tools: &T) -> String {
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    let mut read = 0;
    for topic in ["document-to-model", "naming", "business-objects", "documents-on-process"] {
        if let Ok(value) = tools.call("get_methodology", json!({"topic": topic, "compact": true})).await {
            digest.update(topic.as_bytes());
            digest.update(value.to_string().as_bytes());
            read += 1;
        }
    }
    if read == 0 {
        return String::new();
    }
    digest.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Takes up the processes the G1 reading already designed for this document, when they are in the
/// language asked for and meet the handover. modelM8 checks the text again (it costs no model time),
/// so what is built is as validated as a fresh design. `None` means: design it again.
pub(crate) async fn from_stored<T: ModelTools>(tools: &T, stored: &Value, args: &DesignArgs<'_>) -> Option<Vec<Design>> {
    if stored["languageName"].as_str() != Some(args.language_name) {
        return None;
    }
    let now = method_version(tools).await;
    if now.is_empty() || stored["methodVersion"].as_str() != Some(now.as_str()) {
        return None;
    }
    let mut designs = Vec::new();
    for process in stored["processes"].as_array()? {
        let text = process["text"].as_str()?.to_owned();
        let proposal = tools.call("propose_model_from_text", json!({"text": text, "language": args.language_name})).await.ok()?;
        let raw = Raw {
            title: process["title"].as_str()?.to_owned(),
            purpose: process["purpose"].as_str().unwrap_or_default().to_owned(),
            source: process["source"].as_str().unwrap_or_default().to_owned(),
            text: text.clone(),
            ..Raw::default()
        };
        if !problems(&raw, &proposal).0.is_empty() {
            return None;
        }
        designs.push(Design {
            title: raw.title, purpose: raw.purpose, source: raw.source, text, proposal,
            notes: process["notes"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_owned)).collect(),
        });
    }
    if args.only_handover {
        let meets = |d: &Design| {
            args.hands_over.iter().all(|bo| has_line(&d.text, "output:", bo))
                && args.receives.iter().all(|bo| has_line(&d.text, "input:", bo))
        };
        let one = designs.into_iter().find(meets)?;
        designs = vec![one];
    }
    (!designs.is_empty() && handover_unmet(args, &designs).is_empty()).then_some(designs)
}

/// Designs the processes of one document, section by section, and has modelM8 check each.
pub(crate) async fn design<T: ModelTools>(tools: &T, ask: &Ask<'_>, args: &mut DesignArgs<'_>) -> Result<Vec<Design>, String> {
    args.guidance = modelm8_method_parts(tools).await;
    if args.guidance.is_empty() {
        args.guidance = modelm8_guidance(tools).await;
    }
    crate::debuglog::log("design.guidance", json!({"chars": args.guidance.chars().count(), "text": args.guidance}));
    let args = &*args;
    let size = args.source_text.chars().count();
    if size > MAX_SOURCE_CHARS {
        return Err(format!("{}: dokumentet är för långt ({size} tecken, högst {MAX_SOURCE_CHARS}).", args.entry_title));
    }
    let system = system_message(args)?;
    let units = split_units(args.source_text);
    if units.is_empty() {
        return Err(format!("{}: dokumentet har ingen text.", args.entry_title));
    }
    let mut designs = Vec::new();
    let mut left_out: Vec<String> = Vec::new();
    for (index, unit) in units.iter().enumerate() {
        let message = unit_message(args, unit, index + 1, units.len(), &designs);
        let (made, refused) = design_unit(tools, ask, args, &system, &message).await?;
        designs.extend(made);
        designs = merge_duplicates(designs);
        left_out.extend(refused);
    }
    let mut designs = merge_duplicates(designs);
    if !args.only_handover {
        designs = merge_fragments(tools, ask, args, &system, designs).await;
    }
    if args.only_handover {
        let meets = |d: &Design| {
            args.hands_over.iter().all(|bo| has_line(&d.text, "output:", bo))
                && args.receives.iter().all(|bo| has_line(&d.text, "input:", bo))
        };
        let position = designs.iter().position(meets).unwrap_or(0);
        if !designs.is_empty() {
            designs = vec![designs.swap_remove(position)];
        }
    }
    if designs.is_empty() {
        let why = if left_out.is_empty() { String::new() } else { format!(" {}", left_out.join(" ")) };
        return Err(format!("{}: ingen process kunde utformas ur dokumentet.{why}", args.entry_title));
    }
    // What modelM8 did not accept after the corrections is left out, and the person is told.
    if let Some(first) = designs.first_mut() {
        first.notes.extend(left_out);
    }
    align_chain(tools, &mut designs, args.language_name).await;
    if !handover_unmet(args, &designs).is_empty() {
        // Kept: the handover check at the end of the pilot reports the mismatch honestly.
        for design in &mut designs {
            design.notes.push("Överlämningen mot grannprocessen kunde inte uppfyllas i utformningen.".into());
        }
    }
    Ok(designs)
}

/// One section: one answer from the model, then corrections in the same conversation until modelM8
/// and the method have no objections left, or the attempts are used.
async fn design_unit<T: ModelTools>(
    tools: &T,
    ask: &Ask<'_>,
    args: &DesignArgs<'_>,
    system: &str,
    message: &str,
) -> Result<(Vec<Design>, Vec<String>), String> {
    let mut history: Vec<String> = Vec::new();
    let mut sent = message.to_owned();
    let mut reply = ask
        .converse(system, &history, &sent)
        .await
        .map_err(|e| format!("{}: utformningen misslyckades: {e}", args.entry_title))?;
    let mut raws = parse_blocks(&reply);
    raws.truncate(4);
    for attempt in 0..MAX_ATTEMPTS {
        let last = attempt + 1 == MAX_ATTEMPTS;
        let mut proposals = Vec::new();
        let mut objections: Vec<(usize, Vec<String>)> = Vec::new();
        let mut refused: Vec<(usize, String)> = Vec::new();
        for (n, raw) in raws.iter().enumerate() {
            let proposal = tools
                .call("propose_model_from_text", json!({"text": raw.text, "language": args.language_name}))
                .await
                .map_err(|e| format!("{}: modellförslaget misslyckades: {e}", raw.title))?;
            let (hard, soft) = problems(raw, &proposal);
            if !hard.is_empty() && last {
                refused.push((n, format!("Processen \"{}\" utelämnades: modelM8 godtog den inte efter rättning: {}", raw.title, hard.join(" "))));
            }
            if !hard.is_empty() || (!soft.is_empty() && !last) {
                objections.push((n, [hard, soft.clone()].concat()));
            }
            proposals.push((proposal, soft));
        }
        if objections.is_empty() || last {
            let left_out: Vec<String> = refused.iter().map(|(_, why)| why.clone()).collect();
            let designs = raws
                .into_iter()
                .zip(proposals)
                .enumerate()
                .filter(|(n, _)| !refused.iter().any(|(r, _)| r == n))
                .map(|(_, (raw, (proposal, soft)))| {
                    let notes = soft
                        .into_iter()
                        .chain(advisories(&proposal))
                        .chain(raw.gaps.iter().map(|gap| format!("Källan säger inte: {gap}")))
                        .collect();
                    Design {
                        title: raw.title,
                        purpose: raw.purpose,
                        source: if raw.source.is_empty() { args.file.to_owned() } else { raw.source },
                        text: raw.text,
                        proposal,
                        notes,
                    }
                })
                .collect();
            return Ok((designs, left_out));
        }
        let listed: String = objections
            .iter()
            .map(|(n, found)| {
                format!(
                    "Block \"{}\":\n{}",
                    raws[*n].title,
                    found.iter().take(12).map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n")
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        history.push(sent);
        history.push(reply.clone());
        sent = format!(
            "modelM8 eller metoden har invändningar mot dessa block:\n\n{listed}\n\nDu har källan ovan. Skriv bara de rättade blocken, med samma \
titel och i samma format. Behåll det som är rätt och hitta inte på något som källan inte säger."
        );
        reply = ask
            .converse(system, &history, &sent)
            .await
            .map_err(|e| format!("{}: rättningen misslyckades: {e}", args.entry_title))?;
        let fixed = parse_blocks(&reply);
        for (position, (n, _)) in objections.iter().enumerate() {
            let replacement = fixed
                .iter()
                .position(|f| f.title.eq_ignore_ascii_case(&raws[*n].title))
                .or_else(|| (position < fixed.len()).then_some(position));
            if let Some(index) = replacement {
                let fixed = &fixed[index];
                let old = &raws[*n];
                raws[*n] = Raw {
                    source: if fixed.source.is_empty() { old.source.clone() } else { fixed.source.clone() },
                    purpose: if fixed.purpose.is_empty() { old.purpose.clone() } else { fixed.purpose.clone() },
                    title: fixed.title.clone(),
                    text: fixed.text.clone(),
                    gaps: if fixed.gaps.is_empty() { old.gaps.clone() } else { fixed.gaps.clone() },
                };
            }
        }
    }
    Ok((Vec::new(), Vec::new()))
}

/// The last step: the model reads the list of what was made and says which processes are pieces of
/// one flow that a section boundary cut apart. Each such group is rewritten as one process, and
/// modelM8 must accept it, otherwise the pieces stay as they were.
async fn merge_fragments<T: ModelTools>(tools: &T, ask: &Ask<'_>, args: &DesignArgs<'_>, system: &str, designs: Vec<Design>) -> Vec<Design> {
    if designs.len() < 2 {
        return designs;
    }
    let list: String = designs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let activities: Vec<&str> = d
                .text
                .lines()
                .filter_map(|l| l.trim().strip_prefix("Aktivitet:").or_else(|| l.trim().strip_prefix("aktivitet:")))
                .map(|a| a.split('—').next().unwrap_or(a).trim())
                .collect();
            let flagged: Vec<&str> = d.notes.iter().filter(|n| n.starts_with("[detail-level]")).map(String::as_str).collect();
            let flag = if flagged.is_empty() { String::new() } else { format!(" — modelM8 varnar: {}", flagged.join(" ")) };
            format!("{}. {} — syfte: {} — aktiviteter: {}{flag}", i + 1, d.title, d.purpose, activities.join("; "))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let ask_groups = format!(
        "Källdokument: {} ({}). Processerna nedan utformades ur dokumentet del för del.\n{list}\n\n\
Är några av dem delar av SAMMA flöde, där en del av dokumentet tog slut mitt i flödet och fortsättningen blev en egen process? Gäller också en process som modelM8 varnar för \
(för liten, kanske del av en granne): hör den ihop med en granne i samma flöde och med samma syfte, ska de vara en process. Svara bara med grupper, \
en grupp per rad, med numren åtskilda av kommatecken, till exempel `2,3`. Slå bara ihop när det tydligt är samma flöde med samma syfte, aldrig bara för att processerna \
handlar om närliggande saker. Finns inga sådana: svara `Inga`.",
        args.entry_title, args.file
    );
    let Ok(answer) = ask.converse(system, &[], &ask_groups).await else { return designs };
    let mut used = vec![false; designs.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for line in answer.lines() {
        let mut group: Vec<usize> = line
            .split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse::<usize>().ok())
            .filter(|n| (1..=designs.len()).contains(n))
            .map(|n| n - 1)
            .collect();
        group.dedup();
        if group.len() >= 2 && group.iter().all(|i| !used[*i]) {
            group.iter().for_each(|i| used[*i] = true);
            groups.push(group);
        }
    }
    let mut merged: Vec<(usize, Option<Design>)> = Vec::new();
    for group in groups {
        let parts: String = group
            .iter()
            .map(|i| format!("=== {} ===\nSyfte: {}\n{}", designs[*i].title, designs[*i].purpose, designs[*i].text))
            .collect::<Vec<_>>()
            .join("\n\n");
        let message = format!(
            "Dessa block är delar av samma flöde. Skriv ETT block för hela flödet i samma format, i flödets ordning, med en titel som täcker hela flödet. \
Ta inte bort något som finns, hitta inte på något, och låt inte ett affärsobjekt som ett block lämnar och nästa tar emot stå som både Output och Input.\n\n{parts}"
        );
        let Ok(reply) = ask.converse(system, &[], &message).await else { continue };
        let Some(raw) = parse_blocks(&reply).into_iter().next() else { continue };
        let Ok(proposal) = tools.call("propose_model_from_text", json!({"text": raw.text, "language": args.language_name})).await else { continue };
        let (hard, soft) = problems(&raw, &proposal);
        if !hard.is_empty() {
            continue;
        }
        let first = &designs[group[0]];
        let mut notes: Vec<String> = group.iter().flat_map(|i| designs[*i].notes.clone()).collect();
        notes.retain(|n| !n.starts_with("Samma process fanns"));
        notes.extend(soft);
        notes.extend(advisories(&proposal));
        notes.push(format!("{} delar av samma flöde slogs ihop till en process.", group.len()));
        merged.push((
            group[0],
            Some(Design {
                title: raw.title,
                purpose: if raw.purpose.is_empty() { first.purpose.clone() } else { raw.purpose },
                source: first.source.clone(),
                text: raw.text,
                proposal,
                notes,
            }),
        ));
        for i in &group[1..] {
            merged.push((*i, None));
        }
    }
    designs
        .into_iter()
        .enumerate()
        .filter_map(|(i, d)| match merged.iter_mut().find(|(at, _)| *at == i) {
            Some((_, replacement)) => replacement.take(),
            None => Some(d),
        })
        .collect()
}

/// A process described in two sections comes back twice. The fuller one stays, the other is dropped.
fn merge_duplicates(designs: Vec<Design>) -> Vec<Design> {
    let key = |title: &str| title.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let activities = |d: &Design| d.text.lines().filter(|l| l.trim().to_lowercase().contains("aktivitet:")).count();
    let mut kept: Vec<Design> = Vec::new();
    for design in designs {
        match kept.iter().position(|k| key(&k.title) == key(&design.title)) {
            Some(i) if activities(&design) > activities(&kept[i]) => {
                kept[i] = design;
                kept[i].notes.push("Samma process fanns i flera delar av dokumentet; den mest utförliga behölls.".into());
            }
            Some(i) => {
                let note = "Samma process fanns i flera delar av dokumentet; den mest utförliga behölls.".to_owned();
                if !kept[i].notes.contains(&note) {
                    kept[i].notes.push(note);
                }
            }
            None => kept.push(design),
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_are_read_with_purpose_and_source_kept_apart() {
        let reply = "Här kommer:\n=====\nProcess: Hantera ärende\nSyfte: Ta emot ärenden.\nKälla: Rutin.docx — Hantering\nInput: Ärende\n\
Aktivitet: Registrera — ansvarig: Support\nOutput: Registrerat ärende\n=====\nProcess: Tom\nSyfte: x\n";
        let blocks = parse_blocks(reply);
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].title, "Hantera ärende");
        assert_eq!(blocks[0].purpose, "Ta emot ärenden.");
        assert_eq!(blocks[0].source, "Rutin.docx — Hantering");
        assert!(!blocks[0].text.contains("Syfte"));
        assert!(blocks[0].text.contains("Aktivitet: Registrera"));
    }

    #[test]
    fn gaps_reported_after_the_block_are_notes_not_lines_of_the_model_text() {
        let reply = "=====\nProcess: Hantera ärende\nAktivitet: Registrera — ansvarig: Support\nOutput: Registrerat ärende\nLuckor: Källan säger inte vem som avslutar ärendet.\n";
        let blocks = parse_blocks(reply);
        assert_eq!(blocks[0].gaps, vec!["Källan säger inte vem som avslutar ärendet.".to_owned()]);
        assert!(!blocks[0].text.to_lowercase().contains("lucka") && !blocks[0].text.to_lowercase().contains("luckor"));
    }

    #[test]
    fn modelm8s_advisories_become_notes_as_worded_and_are_not_problems() {
        let proposal = json!({"chain": [{"kind": "activity"}], "namingChecks": [],
            "advisories": [{"rule": "detail-level", "title": "P", "severity": "warning", "hint": "Höj nivån."}]});
        assert_eq!(advisories(&proposal), vec!["[detail-level] Höj nivån.".to_owned()]);
        let (hard, soft) = problems(&Raw::default(), &proposal);
        assert!(hard.is_empty() && soft.is_empty());
    }

    #[test]
    fn a_short_process_is_not_a_finding() {
        let raw = Raw { title: "P".into(), text: "Aktivitet: A".into(), ..Raw::default() };
        let proposal = json!({"chain": [{"kind": "activity"}, {"kind": "activity"}], "activities": [], "namingChecks": []});
        let (hard, soft) = problems(&raw, &proposal);
        assert!(hard.is_empty() && soft.is_empty(), "{hard:?} {soft:?}");
    }

    #[test]
    fn a_failed_check_is_shown_with_modelm8s_rule_id_and_hint_unchanged() {
        let failed = json!({"title": "Bedömd förfrågan", "pass": false, "rule": "status-echo", "hint": "Namnge värdet, inte aktiviteten böjd."});
        assert_eq!(finding(&failed).unwrap(), "[status-echo] \"Bedömd förfrågan\": Namnge värdet, inte aktiviteten böjd.");
        let older = json!({"title": "X", "pass": false, "hint": "Kortare."});
        assert_eq!(finding(&older).unwrap(), "\"X\": Kortare.");
        assert!(finding(&json!({"title": "Y", "pass": true, "rule": "title-length"})).is_none());
    }

    fn args_for<'a>(text: &'a str) -> DesignArgs<'a> {
        DesignArgs {
            entry_title: "Titel", file: "a/b.docx", source_text: text, card_hint: None, language_name: "svenska",
            hands_over: vec![], receives: vec![], only_handover: false, guidance: String::new(), corrections: String::new(),
        }
    }

    #[test]
    fn modelm8s_method_goes_unchanged_into_the_system_message_before_jaines_addendum() {
        let mut args = args_for("text");
        args.guidance = ["Del ett", "Del två"].join(PART_SEP);
        let system = system_message(&args).unwrap();
        let (one, two, ours) = (system.find("Del ett"), system.find("Del två"), system.find(METHOD));
        assert!(one.is_some() && one < two && two < ours, "{system}");
        args.guidance = "x".repeat(MAX_SYSTEM_CHARS + 1);
        assert!(system_message(&args).is_err());
    }

    #[test]
    fn a_document_is_cut_into_sections_at_headings_and_nothing_is_lost() {
        let paragraph = |n: usize| format!("Stycke {n}. {}\n", "ord ".repeat(300));
        let mut text = String::new();
        for n in 0..12 {
            if n % 3 == 0 {
                text.push_str(&format!("\nRubrik {n}\n\n"));
            }
            text.push_str(&paragraph(n));
        }
        let units = split_units(&text);
        assert!(units.len() > 2);
        assert!(units.iter().all(|u| u.chars().count() <= UNIT_CHARS + 1), "{:?}", units.iter().map(|u| u.chars().count()).collect::<Vec<_>>());
        let words = |t: &str| t.split_whitespace().map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(words(&units.concat()), words(&text));
        // A heading starts a section once the one before it is long enough.
        assert!(units.iter().skip(1).any(|u| u.trim_start().starts_with("Rubrik")), "{:?}", units.iter().map(|u| u.lines().next().unwrap_or("").to_owned()).collect::<Vec<_>>());
    }

    #[test]
    fn a_line_longer_than_a_section_is_cut_and_a_short_text_is_one_section() {
        let long = "x".repeat(UNIT_CHARS * 2 + 10);
        let units = split_units(&long);
        assert!(units.len() >= 3 && units.iter().all(|u| u.chars().count() <= UNIT_CHARS));
        assert_eq!(split_units("Kort text\nandra raden").len(), 1);
        assert!(split_units("  \n \n").is_empty());
    }

    #[test]
    fn a_process_in_two_sections_is_kept_once_with_the_fuller_text() {
        let design = |title: &str, activities: usize| Design {
            title: title.into(), purpose: String::new(), source: String::new(),
            text: (0..activities).map(|n| format!("Aktivitet: Steg {n}")).collect::<Vec<_>>().join("\n"),
            proposal: Value::Null, notes: vec![],
        };
        let merged = merge_duplicates(vec![design("Hantera ärende", 2), design("hantera  ärende", 5), design("Annan", 1)]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].text.lines().count(), 5);
        assert!(merged[0].notes.iter().any(|n| n.contains("flera delar")));
    }

    struct Parts;
    impl ModelTools for Parts {
        async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            assert_eq!((name, args["topic"].as_str(), args["compact"].as_bool()), ("get_methodology", Some("document-to-model"), Some(true)));
            Ok(json!({"data": {"parts": [{"topic": "document-to-model", "text": "Steg"}, {"topic": "text-format", "text": "Format"}]}}))
        }
    }

    #[tokio::test]
    async fn the_method_package_is_read_from_parts() {
        assert_eq!(modelm8_method_parts(&Parts).await, ["Steg", "Format"].join(PART_SEP));
    }

    #[test]
    fn a_handover_is_met_only_by_the_exact_object() {
        let design = |text: &str| Design {
            title: "P".into(), purpose: String::new(), source: String::new(), text: text.into(),
            proposal: Value::Null, notes: vec![],
        };
        let args = DesignArgs {
            entry_title: "t", file: "f", source_text: "", card_hint: None, language_name: "svenska",
            hands_over: vec!["Överlämningspaket".into()], receives: vec![], only_handover: false, guidance: String::new(), corrections: String::new(),
        };
        assert!(handover_unmet(&args, &[design("Output: Överlämningspaket")]).is_empty());
        assert_eq!(handover_unmet(&args, &[design("Output: Paket")]).len(), 1);
    }

    struct Accepting;
    impl ModelTools for Accepting {
        async fn call(&self, _name: &str, _args: Value) -> Result<Value, String> {
            Ok(json!({"chain": [{"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}],
                "activities": [{"title": "A", "performers": ["R"]}], "namingChecks": []}))
        }
    }

    #[tokio::test]
    async fn the_g1_design_is_reused_only_when_language_handover_and_method_version_fit() {
        let version = method_version(&Accepting).await;
        assert!(!version.is_empty());
        let stored = json!({"languageName": "svenska", "methodVersion": version, "processes": [
            {"title": "P", "purpose": "", "source": "", "text": "Input: Order\nAktivitet: Skicka\nOutput: Paket", "notes": []}]});
        let args = |lang: &'static str, hands_over: Vec<String>| DesignArgs {
            entry_title: "t", file: "f", source_text: "", card_hint: None, language_name: lang,
            hands_over, receives: vec![], only_handover: false, guidance: String::new(), corrections: String::new(),
        };
        assert_eq!(from_stored(&Accepting, &stored, &args("svenska", vec!["Paket".into()])).await.map(|d| d.len()), Some(1));
        assert!(from_stored(&Accepting, &stored, &args("English", vec![])).await.is_none());
        assert!(from_stored(&Accepting, &stored, &args("svenska", vec!["Faktura".into()])).await.is_none());
        let mut older = stored.clone();
        older["methodVersion"] = json!("annan");
        assert!(from_stored(&Accepting, &older, &args("svenska", vec![])).await.is_none());
        older.as_object_mut().unwrap().remove("methodVersion");
        assert!(from_stored(&Accepting, &older, &args("svenska", vec![])).await.is_none());
    }

    #[test]
    fn a_rejection_note_and_the_handover_reach_every_section_message() {
        let mut args = args_for("text");
        args.corrections = format!("Fel roller\n{}", "x".repeat(5000));
        args.hands_over = vec!["Överlämningspaket".into()];
        let message = unit_message(&args, "innehåll", 2, 3, &[]);
        assert!(message.contains("del 2 av 3") && message.contains("avslog förra versionen") && message.contains("Fel roller"));
        assert!(message.contains("Output: Överlämningspaket") && message.ends_with("innehåll"));
        assert!(message.chars().count() < 6000);
    }

    #[test]
    fn a_later_section_is_told_about_the_open_process_so_it_can_continue_it() {
        let args = args_for("text");
        let first = Design {
            title: "Hantera order".into(), purpose: String::new(), source: String::new(),
            text: "Aktivitet: Registrera — ansvarig: Säljare".into(), proposal: json!({}), notes: vec![],
        };
        let message = unit_message(&args, "innehåll", 2, 3, &[first]);
        assert!(message.contains("Hantera order") && message.contains("Aktivitet: Registrera") && message.contains("exakt samma titel"));
        assert!(!unit_message(&args, "innehåll", 1, 3, &[]).contains("tidigare delar"));
    }

    #[test]
    fn missing_roles_and_status_echoes_are_problems_for_the_model_to_fix() {
        let raw = Raw { title: "P".into(), text: "Output: Resultat av x".into(), ..Raw::default() };
        let proposal = json!({"chain": [{"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}],
            "activities": [{"title": "A", "performers": []}], "namingChecks": []});
        let (hard, soft) = problems(&raw, &proposal);
        assert!(hard.is_empty());
        assert!(soft.iter().any(|p| p.contains("Resultat av")));
    }
}
