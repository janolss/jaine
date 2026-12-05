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

const MAX_SOURCE_CHARS: usize = 30_000;
const MAX_ATTEMPTS: usize = 3;
const PART_CHARS: usize = 5000;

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

struct Raw {
    title: String,
    purpose: String,
    source: String,
    text: String,
}

fn parse_blocks(reply: &str) -> Vec<Raw> {
    let mut blocks = Vec::new();
    for part in reply.split("\n=====") {
        let mut title = String::new();
        let (mut purpose, mut source) = (String::new(), String::new());
        let mut lines = Vec::new();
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
            } else {
                if let Some(rest) = lower.strip_prefix("process:") {
                    title = line[line.len() - rest.len()..].trim().to_owned();
                }
                lines.push(drop_empty_roles(line));
            }
        }
        let has_activity = lines.iter().any(|l| l.to_lowercase().starts_with("aktivitet:"));
        if !title.is_empty() && has_activity {
            blocks.push(Raw { title, purpose, source, text: lines.join("\n") });
        }
    }
    blocks
}

/// `— ansvarig: inte specificerad` is not a role: the part is dropped, the gap is reported.
fn drop_empty_roles(line: &str) -> String {
    let parts: Vec<&str> = line.split(" — ").collect();
    let kept: Vec<&str> = parts
        .iter()
        .copied()
        .filter(|part| {
            let lower = part.trim().to_lowercase();
            let Some(value) = lower.strip_prefix("ansvarig:") else { return true };
            let value = value.trim();
            !(value.is_empty()
                || ["inte ", "ej ", "okänd", "saknas", "n/a", "ingen", "ospecificerad", "framgår inte", "not specified"]
                    .iter()
                    .any(|w| value.starts_with(w)))
        })
        .collect();
    kept.join(" — ")
}

const EN_WORDS: &[&str] = &["and", "the", "of", "for", "with", "to", "from", "in", "on", "by", "or", "a", "an"];
const SV_WORDS: &[&str] = &["och", "att", "för", "med", "av", "till", "i", "på", "som", "en", "ett", "den", "det"];

/// Titles that are sentences, lists or mixed language, with the limit that applies.
/// The modelM8 naming check only looks at the first word, so this is checked here.
fn title_problems(text: &str, language: &str) -> Vec<String> {
    title_issues(text, language).into_iter().map(|(_, problem)| problem).collect()
}

/// Each offending title with the objection to it.
fn title_issues(text: &str, language: &str) -> Vec<(String, String)> {
    let lang = language.to_lowercase();
    let foreign: Option<&[&str]> = if lang.contains("svensk") || lang.contains("swedish") {
        Some(EN_WORDS)
    } else if lang.contains("english") || lang.contains("engelsk") {
        Some(SV_WORDS)
    } else {
        None
    };
    let mut problems: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        let lower = line.to_lowercase();
        let body = lower
            .strip_prefix("ja:")
            .or_else(|| lower.strip_prefix("nej:"))
            .map_or(lower.as_str(), str::trim);
        let original = &line[line.len() - body.len()..];
        let (kind, rest, max_words, max_chars) = if let Some(r) = body.strip_prefix("process:") {
            ("processen", &original[original.len() - r.len()..], 5, 40)
        } else if let Some(r) = body.strip_prefix("aktivitet:") {
            ("aktiviteten", &original[original.len() - r.len()..], 5, 40)
        } else if let Some(r) = body.strip_prefix("output:") {
            ("resultatet", &original[original.len() - r.len()..], 5, 40)
        } else if let Some(r) = body.strip_prefix("input:") {
            ("indata", &original[original.len() - r.len()..], 5, 40)
        } else {
            continue;
        };
        let title = rest.split(" — ").next().unwrap_or("").trim().trim_matches('`');
        if title.is_empty() {
            continue;
        }
        let words = title.split_whitespace().count();
        let mut why = Vec::new();
        if words > max_words {
            why.push(format!("för lång ({words} ord; högst {max_words})"));
        } else if title.chars().count() > max_chars {
            why.push(format!("för lång ({} tecken; högst {max_chars})", title.chars().count()));
        }
        if title.contains(',') || title.contains(';') {
            why.push("innehåller en uppräkning (komma)".into());
        }
        if title.contains('(') || title.contains(" / ") {
            why.push("innehåller parentes eller snedstreck med tillägg".into());
        }
        if let Some(list) = foreign {
            let words_lower = title.to_lowercase();
            if let Some(hit) = words_lower
                .split(|c: char| !c.is_alphanumeric())
                .find(|w| list.contains(w))
            {
                why.push(format!("innehåller ordet \"{hit}\" på fel språk; skriv titeln på {language}"));
            }
        }
        if !why.is_empty() {
            problems.push((
                title.to_owned(),
                format!("Titeln på {kind} \"{title}\" är fel: {}. Skriv en kort, saklig titel enligt metoden.", why.join("; ")),
            ));
        }
    }
    problems
}

fn role_gaps(text: &str) -> usize {
    text.lines()
        .filter(|l| {
            let lower = l.trim().to_lowercase();
            let body = lower.strip_prefix("ja:").or_else(|| lower.strip_prefix("nej:")).map_or(lower.as_str(), str::trim);
            body.starts_with("aktivitet:") && !lower.contains("ansvarig:")
        })
        .count()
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
    let activities = body["activities"].as_array().cloned().unwrap_or_default();
    let count = chain.iter().filter(|n| n["kind"] == "activity").count().max(activities.len());
    if count < 3 {
        soft.push(format!("Processen har bara {count} aktiviteter; riktvärdet är 4–9."));
    } else if count > 12 {
        soft.push(format!("Processen har {count} aktiviteter; slå ihop detaljsteg till 4–9."));
    }
    soft.extend(body["namingChecks"].as_array().into_iter().flatten().filter_map(finding));
    if raw.text.to_lowercase().contains("resultat av ") {
        soft.push("Skriv namngivna resultat, inte \"Resultat av …\".".into());
    }
    (hard, soft)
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
    let Ok(value) = tools.call("get_methodology", json!({"topic": "document-to-model"})).await else { return String::new() };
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

/// A session gives the model its last 16 turns, so at most 8 messages with their answers, and a turn
/// holds 6 000 characters. The document, the method and the task share those 8 messages.
const MAX_MESSAGES: usize = 8;
const MESSAGE_CHARS: usize = 5700;

/// The method as messages: modelM8's parts unchanged, packed together as tightly as one message
/// allows, then what JAIne adds. Older advice (one text without parts) goes together with JAIne's
/// addendum in one message, as before. No message passes the limit.
fn method_messages(guidance: &str) -> Vec<String> {
    if !guidance.contains(PART_SEP) {
        return vec![format!("{METHOD}\n{guidance}\nLäs detta. Svara endast med OK.")];
    }
    let texts: Vec<&str> = guidance.split(PART_SEP).chain([METHOD]).collect();
    let mut packed: Vec<String> = Vec::new();
    for text in texts {
        match packed.last_mut() {
            Some(last) if last.chars().count() + text.chars().count() + 2 <= MESSAGE_CHARS => {
                last.push_str("\n\n");
                last.push_str(text);
            }
            _ => packed.push(text.chars().take(MESSAGE_CHARS).collect()),
        }
    }
    packed.into_iter().map(|text| format!("{text}\nLäs detta. Svara endast med OK.")).collect()
}

fn source_parts(args: &DesignArgs) -> Vec<String> {
    let text: String = args.source_text.chars().take(MAX_SOURCE_CHARS).collect();
    let chars: Vec<char> = text.chars().collect();
    let pieces: Vec<String> = chars.chunks(PART_CHARS).map(|c| c.iter().collect()).collect();
    let total = pieces.len();
    pieces
        .into_iter()
        .enumerate()
        .map(|(i, piece)| {
            format!(
                "Källdokument: {} ({}) — del {} av {total}.\n\n{piece}\n\nSvara endast med OK.",
                args.entry_title, args.file, i + 1
            )
        })
        .collect()
}

fn instruction(args: &DesignArgs, extra: &str) -> Vec<String> {
    let mode = if args.only_handover {
        "Utforma bara den detaljprocess i dokumentet som deltar i överlämningen nedan (högst ett block)."
    } else {
        "Utforma alla detaljprocesser dokumentet beskriver (vanligtvis 1–4 block)."
    };
    let mut handover = String::new();
    for bo in &args.hands_over {
        handover.push_str(&format!(
            "- Processen lämnar över affärsobjektet `{bo}`: skriv exakt `Output: {bo}` som slutresultat.\n"
        ));
    }
    for bo in &args.receives {
        handover.push_str(&format!(
            "- Processen tar emot affärsobjektet `{bo}`: skriv exakt `Input: {bo}` som start.\n"
        ));
    }
    if !args.corrections.trim().is_empty() {
        handover.push_str(&format!(
            "- Verksamheten avslog förra versionen med denna kommentar. Rätta det den pekar på, ändra inget annat i onödan:\n  {}\n",
            args.corrections.trim().chars().take(1200).collect::<String>().replace('\n', " ")
        ));
    }
    let hint = args
        .card_hint
        .map(|card| {
            let card: String = card.chars().take(1200).collect();
            format!("\nEtt tidigare processkort (hjälp; det kan vara ofullständigt eller fel, källan gäller):\n{card}\n")
        })
        .unwrap_or_default();
    let mut messages = source_parts(args);
    messages.extend(method_messages(&args.guidance));
    messages.push(format!(
        "Uppgift: utforma processmodeller av källdokumentet {title} ({file}), som du fick i delar ovan, enligt metoden och modelM8:s råd. {mode} \
Skriv titlar på processer, aktiviteter och affärsobjekt på {lang}; roller och systemnamn behåller du som i källan. \
Hitta inte på roller, system eller steg som källan inte nämner. Anropa inga verktyg.\n\n\
{BLOCK_FORMAT}\n{handover}{extra}{hint}\n\
Svara bara med blocken.",
        lang = args.language_name,
        title = args.entry_title,
        file = args.file,
    ));
    messages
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
async fn align_chain<T: ModelTools>(tools: &T, designs: &mut [Design]) {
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
        let Ok(proposal) = tools.call("propose_model_from_text", json!({"text": text})).await else { continue };
        let raw = Raw { title: current.title.clone(), purpose: current.purpose.clone(), source: current.source.clone(), text: text.clone() };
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
        if let Ok(value) = tools.call("get_methodology", json!({"topic": topic})).await {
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
        let proposal = tools.call("propose_model_from_text", json!({"text": text})).await.ok()?;
        let raw = Raw {
            title: process["title"].as_str()?.to_owned(),
            purpose: process["purpose"].as_str().unwrap_or_default().to_owned(),
            source: process["source"].as_str().unwrap_or_default().to_owned(),
            text: text.clone(),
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

/// Designs the processes of one document and has modelM8 check each.
pub(crate) async fn design<T: ModelTools>(tools: &T, ask: &Ask<'_>, args: &mut DesignArgs<'_>) -> Result<Vec<Design>, String> {
    args.guidance = modelm8_method_parts(tools).await;
    // The package and the document must fit in the messages a session keeps (the task is one more).
    let fits = |args: &DesignArgs| source_parts(args).len() + method_messages(&args.guidance).len() < MAX_MESSAGES;
    let mut too_long = false;
    if !args.guidance.is_empty() && !fits(args) {
        too_long = true;
        args.guidance.clear();
    }
    if args.guidance.is_empty() {
        args.guidance = modelm8_guidance(tools).await;
    }
    crate::debuglog::log("design.guidance", json!({"chars": args.guidance.chars().count(), "text": args.guidance}));
    let args = &*args;
    let mut extra = String::new();
    let mut last: Vec<Design> = Vec::new();
    for _ in 0..MAX_ATTEMPTS {
        let reply = ask
            .ask_parts(instruction(args, &extra))
            .await
            .map_err(|e| format!("{}: utformningen misslyckades: {e}", args.entry_title))?;
        let mut raws = parse_blocks(&reply);
        if args.only_handover {
            raws.truncate(1);
        }
        raws.truncate(4);
        if raws.is_empty() {
            extra = "\nFörra svaret hade inga block i rätt format. Följ formatet exakt.\n".into();
            continue;
        }
        let mut designs = Vec::new();
        for raw in raws {
            designs.push(checked(tools, ask, args, raw).await?);
        }
        align_chain(tools, &mut designs).await;
        let unmet = handover_unmet(args, &designs);
        if unmet.is_empty() {
            note_long_source(&mut designs, too_long);
            return Ok(designs);
        }
        extra = format!("\nFörra försöket uppfyllde inte överlämningen: {} Rätta det.\n", unmet.join(" "));
        last = designs;
    }
    if last.is_empty() {
        return Err(format!("{}: ingen process kunde utformas ur dokumentet.", args.entry_title));
    }
    // Kept: the handover check at the end of the pilot reports the mismatch honestly.
    note_long_source(&mut last, too_long);
    for design in &mut last {
        design.notes.push("Överlämningen mot grannprocessen kunde inte uppfyllas i utformningen.".into());
    }
    Ok(last)
}

/// The document is too long for modelM8's whole method package in the same session, so the shorter advice was used.
fn note_long_source(designs: &mut [Design], too_long: bool) {
    if too_long {
        for design in designs {
            design.notes.push("Dokumentet är för långt för modelM8:s hela metodpaket i en körning; kortare råd användes.".into());
        }
    }
}

/// The names after `ansvarig:` and `används:` one by one: a symbol is one name, so `A och B`,
/// `A / B` and `A, B` become separate names (modelM8 reads a comma list as separate symbols).
fn split_names(value: &str) -> Vec<String> {
    let mut names = vec![value.to_owned()];
    for separator in [", ", " / ", " och ", " and ", " & ", "; "] {
        names = names.iter().flat_map(|n| n.split(separator).map(str::to_owned).collect::<Vec<_>>()).collect();
    }
    names.into_iter().map(|n| n.trim().trim_matches('`').to_owned()).filter(|n| !n.is_empty()).collect()
}

/// Splits every `ansvarig:`/`används:` value into single names.
fn rewrite_names(text: &str, rename: &dyn Fn(&str) -> String) -> String {
    text.lines()
        .map(|line| {
            let parts: Vec<String> = line
                .split(" — ")
                .map(|part| {
                    let lower = part.trim().to_lowercase();
                    for key in ["ansvarig:", "används:"] {
                        if lower.starts_with(key) {
                            let value = part.trim()[key.len()..].trim();
                            let mut seen: Vec<String> = Vec::new();
                            for name in split_names(value) {
                                let name = rename(&name);
                                if !seen.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
                                    seen.push(name);
                                }
                            }
                            return format!("{key} {}", seen.join(", "));
                        }
                    }
                    part.to_owned()
                })
                .collect();
            parts.join(" — ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Roles, systems and templates get one symbol each and are named in the primary language, like
/// the titles; product and system names keep their own. The source is often in another language.
async fn tidy_names(ask: &Ask<'_>, text: &str, language: &str) -> String {
    let split = rewrite_names(text, &|n| n.to_owned());
    let collected = std::cell::RefCell::new(Vec::<String>::new());
    rewrite_names(&split, &|n| {
        collected.borrow_mut().push(n.to_owned());
        n.to_owned()
    });
    let mut names = collected.into_inner();
    names.sort();
    names.dedup();
    if names.is_empty() {
        return split;
    }
    let list: String = names.iter().enumerate().map(|(i, n)| format!("{}. {n}\n", i + 1)).collect();
    let message = format!(
        "Skriv varje namn nedan på {language}. Namnen är roller, system och mallar i en verksamhet. Översätt roller, funktioner och \
dokumentnamn; behåll produktnamn, systemnamn och företagsnamn som de är. Ett namn som redan är på {language} lämnas orört. \
Anropa inga verktyg. Svara med exakt {} rader i samma ordning, formen `nummer. namn`, och inget annat.\n\n{list}",
        names.len()
    );
    let Ok(reply) = ask.ask(message).await else { return split };
    let Ok(done) = crate::phase_job::parse_numbered(&reply, names.len()) else { return split };
    rewrite_names(&split, &|n| {
        names.iter().position(|o| o == n).map_or_else(|| n.to_owned(), |i| done[i].clone())
    })
}

/// A title that is too long is shortened in a small call of its own: the model keeps the meaning
/// and drops the detail, without reading the whole document again.
async fn shorten_titles(ask: &Ask<'_>, text: &str, language: &str) -> String {
    let mut text = text.to_owned();
    for (old, problem) in title_issues(&text, language) {
        let mut current = old.clone();
        let mut why = problem;
        for _ in 0..2 {
            let message = format!(
                "Förkorta den här titeln till 2–4 ord på {language}. Behåll innebörden, ta bort uppräkningar, citat, parenteser och detaljer. \
Svara med bara den nya titeln, utan citattecken och utan förklaring. Anropa inga verktyg.\n\nTitel: {current}\nProblem: {why}"
            );
            let Ok(reply) = ask.ask(message).await else { break };
            let new = reply
                .lines()
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(|c| c == '`' || c == '"' || c == '.')
                .trim()
                .to_owned();
            if new.is_empty() || new == current {
                break;
            }
            current = new;
            match title_issues(&format!("Aktivitet: {current}"), language).into_iter().next() {
                None => {
                    text = text.replace(&old, &current);
                    break;
                }
                Some((_, again)) => why = again,
            }
        }
    }
    text
}

/// Sends one block through modelM8's proposal and lets the model repair what is objected to.
async fn checked<T: ModelTools>(tools: &T, ask: &Ask<'_>, args: &DesignArgs<'_>, mut raw: Raw) -> Result<Design, String> {
    let mut soft_left = Vec::new();
    for attempt in 0..MAX_ATTEMPTS {
        raw.text = shorten_titles(ask, &raw.text, args.language_name).await;
        raw.text = tidy_names(ask, &raw.text, args.language_name).await;
        let early = title_problems(&raw.text, args.language_name);
        let proposal = if early.is_empty() {
            tools
                .call("propose_model_from_text", json!({"text": raw.text}))
                .await
                .map_err(|e| format!("{}: modellförslaget misslyckades: {e}", raw.title))?
        } else {
            Value::Null
        };
        let (mut hard, soft) = if early.is_empty() { problems(&raw, &proposal) } else { (Vec::new(), Vec::new()) };
        hard.extend(early);
        if hard.is_empty() && (soft.is_empty() || attempt + 1 == MAX_ATTEMPTS) {
            let missing = role_gaps(&raw.text);
            return Ok(Design {
                title: raw.title,
                purpose: raw.purpose,
                source: if raw.source.is_empty() { args.file.to_owned() } else { raw.source },
                text: raw.text,
                proposal,
                notes: {
                    let mut notes = soft;
                    if missing > 0 {
                        notes.push(format!("{missing} aktiviteter saknar ansvarig roll i källan (lucka för GAPS)."));
                    }
                    notes
                },
            });
        }
        soft_left = [hard.clone(), soft.clone()].concat();
        if attempt + 1 == MAX_ATTEMPTS {
            break;
        }
        let message = format!(
            "{BLOCK_FORMAT}\nHär är ett block som modelM8 eller metoden har invändningar mot.\n\nBlock:\n=====\n{}\nSyfte: {}\nKälla: {}\n\n\
Invändningar:\n{}\n\nKälldokumentet fick du i delarna ovan; läs det igen och rätta med stöd av det. Skriv det rättade blocket i samma format, \
med bara det blocket, på samma språk. Behåll det som är rätt. Hitta inte på något som källan inte säger. Anropa inga verktyg.",
            raw.text,
            raw.purpose,
            raw.source,
            soft_left.iter().take(12).map(|p| format!("- {p}")).collect::<Vec<_>>().join("\n"),
        );
        let mut messages = source_parts(args);
        messages.extend(method_messages(&args.guidance));
        messages.push(message);
        let reply = ask.ask_parts(messages).await.map_err(|e| format!("{}: rättningen misslyckades: {e}", raw.title))?;
        if let Some(fixed) = parse_blocks(&reply).into_iter().next() {
            raw = Raw {
                source: if fixed.source.is_empty() { raw.source } else { fixed.source },
                purpose: if fixed.purpose.is_empty() { raw.purpose } else { fixed.purpose },
                title: fixed.title,
                text: fixed.text,
            };
        }
    }
    Err(format!("{}: modelM8 godtog inte processen efter rättning: {}", raw.title, soft_left.join(" ")))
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
    fn a_failed_check_is_shown_with_modelm8s_rule_id_and_hint_unchanged() {
        let failed = json!({"title": "Bedömd förfrågan", "pass": false, "rule": "status-echo", "hint": "Namnge värdet, inte aktiviteten böjd."});
        assert_eq!(finding(&failed).unwrap(), "[status-echo] \"Bedömd förfrågan\": Namnge värdet, inte aktiviteten böjd.");
        let older = json!({"title": "X", "pass": false, "hint": "Kortare."});
        assert_eq!(finding(&older).unwrap(), "\"X\": Kortare.");
        assert!(finding(&json!({"title": "Y", "pass": true, "rule": "title-length"})).is_none());
    }

    #[test]
    fn an_unspecified_role_is_dropped() {
        assert_eq!(drop_empty_roles("Aktivitet: A — ansvarig: inte specificerad i källan — används: X"), "Aktivitet: A — används: X");
        assert_eq!(role_gaps("Aktivitet: A\nJa: Aktivitet: B — ansvarig: C"), 1);
    }

    #[test]
    fn essay_titles_and_mixed_language_are_rejected_short_ones_pass() {
        let long = "Process: Leadgenerering och kvalificering (Managed Services/Project/Team/Product)\n\
Aktivitet: Utvärdera teknisk passform, resurstillgång, risk och lönsamhet samt miljökrav — ansvarig: X\n\
Output: Marketing leads, referrals, inbound inquiries, cold calls\nOutput: Qualified Opportunity Record of the year";
        let found = title_problems(long, "Svenska");
        assert!(found.iter().any(|p| p.contains("processen")), "{found:?}");
        assert!(found.iter().any(|p| p.contains("aktiviteten") && p.contains("uppräkning")), "{found:?}");
        assert!(found.iter().any(|p| p.contains("resultatet") && p.contains("fel språk")), "{found:?}");
        let ok = "Process: Hantera lead\nInput: Inkommande förfrågan\nAktivitet: Kvalificera möjlighet — ansvarig: Säljare\nOutput: Kvalificerad möjlighet\nVägval: Är den relevant?\nNej: Output: Avböjd möjlighet";
        assert!(title_problems(ok, "Svenska").is_empty(), "{:?}", title_problems(ok, "Svenska"));
        assert!(title_problems("Output: Go/No-Go-beslut", "Svenska").is_empty());
    }

    #[test]
    fn the_parts_of_modelm8s_method_are_packed_unchanged_before_jaines_addendum() {
        let (a, b) = ("a".repeat(4000), "b".repeat(4000));
        let messages = method_messages(&[a.as_str(), b.as_str()].join(PART_SEP));
        assert_eq!(messages.len(), 2);
        assert!(messages[0].contains(&a) && !messages[0].contains(&b));
        assert!(messages[1].contains(&b) && messages[1].contains(METHOD));
        assert_eq!(method_messages(&["kort", "också kort"].join(PART_SEP)).len(), 1);
        assert_eq!(method_messages("äldre råd").len(), 1);
        let long = "x".repeat(9000);
        assert!(method_messages(&[long.as_str(), "b"].join(PART_SEP)).iter().all(|m| m.chars().count() < 6000));
    }

    struct Parts;
    impl ModelTools for Parts {
        async fn call(&self, name: &str, args: Value) -> Result<Value, String> {
            assert_eq!((name, args["topic"].as_str()), ("get_methodology", Some("document-to-model")));
            Ok(json!({"data": {"parts": [{"topic": "document-to-model", "text": "Steg"}, {"topic": "text-format", "text": "Format"}]}}))
        }
    }

    #[tokio::test]
    async fn the_method_package_is_read_from_parts() {
        assert_eq!(modelm8_method_parts(&Parts).await, ["Steg", "Format"].join(PART_SEP));
    }

    #[test]
    fn no_message_passes_the_limit() {
        let text = "å".repeat(60_000);
        let args = DesignArgs {
            entry_title: "Titel", file: "a/b.docx", source_text: &text, card_hint: Some(&"k".repeat(9000)), language_name: "English",
            hands_over: vec!["X".repeat(100)], receives: vec!["Y".repeat(100)], only_handover: false, guidance: "g".repeat(3500), corrections: String::new(),
        };
        for message in instruction(&args, &"e".repeat(300)) {
            assert!(message.chars().count() < 8000, "{}", message.chars().count());
        }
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
    fn a_rejection_note_reaches_the_design_and_stays_within_the_message_limit() {
        let args = DesignArgs {
            entry_title: "t", file: "f", source_text: "text", card_hint: None, language_name: "svenska",
            hands_over: vec![], receives: vec![], only_handover: false, guidance: String::new(),
            corrections: format!("Fel roller\n{}", "x".repeat(5000)),
        };
        let messages = instruction(&args, "");
        let task = messages.last().unwrap();
        assert!(task.contains("avslog förra versionen") && task.contains("Fel roller"));
        assert!(messages.iter().all(|m| m.chars().count() < 8000));
    }

    #[test]
    fn missing_roles_and_status_echoes_are_problems_for_the_model_to_fix() {
        let raw = Raw { title: "P".into(), purpose: String::new(), source: String::new(), text: "Output: Resultat av x".into() };
        let proposal = json!({"chain": [{"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}, {"kind": "activity"}],
            "activities": [{"title": "A", "performers": []}], "namingChecks": []});
        let (hard, soft) = problems(&raw, &proposal);
        assert!(hard.is_empty());
        assert!(soft.iter().any(|p| p.contains("Resultat av")));
    }

    #[test]
    fn joined_roles_and_systems_become_separate_names() {
        let text = "Aktivitet: Registrera ärende — ansvarig: Kundtjänst och Support — används: Ärendesystem / Mallbibliotek\nOutput: Ärendeunderlag";
        let out = rewrite_names(text, &|n| n.to_owned());
        assert!(out.contains("ansvarig: Kundtjänst, Support"), "{out}");
        assert!(out.contains("används: Ärendesystem, Mallbibliotek"), "{out}");
        assert!(out.contains("Output: Ärendeunderlag"));
    }
}
