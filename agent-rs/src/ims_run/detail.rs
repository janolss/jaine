//! One isolated, tool-free detail draft from the questions in detail_steps. Only the server assigns source ranges,
//! hashes, identity and revision. No 2c8 backend is passed to the generator.
use super::{
    context,
    detail_steps::{self, Asker},
    engine::Job,
    inventory,
    proposal::{self, field, list},
    structured::{Questions, supported},
};
use crate::{provider::LlmProvider, simple_web::ims_sources};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    time::Duration,
};
use uuid::Uuid;

pub(super) fn tool() -> Value {
    json!({"type":"function","function":{
 "name":"ims_generate_detail",
 "description":"After recording the register, draft one detail at a time from the frozen sources before preparation review. A draft made again replaces the one before. Supply additionalSourceIds for referenced role tables, requirements and systems. Read ims-v1/<processId> with ims_read_artifact. No publication.",
 "parameters":{"type":"object","properties":{"processId":{"type":"string"},"additionalSourceIds":{"type":"array","items":{"type":"string"},"maxItems":6}},"required":["processId"]}}})
}

struct Passage {
    source: String,
    hash: String,
    name: String,
    start: usize,
    text: String,
}
impl Passage {
    fn reference(&self, id: &str) -> Value {
        json!({"id":id,"sourceId":self.source,"textVersion":self.hash,"section":self.name,
 "startChar":self.start,"endChar":self.start+self.text.chars().count(),"quote":self.text})
    }
}

// Split on physical rows first so equal headings retain distinct positions.
// Hard-wrap unusually long rows on scalar boundaries, never UTF-8 bytes.
fn passages(source: &str, name: &str, text: &str) -> Vec<Passage> {
    let hash = super::store::digest(text);
    let mut result = vec![];
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let mut chars = line.chars().peekable();
        while chars.peek().is_some() {
            let chunk: String = chars.by_ref().take(520).collect();
            let start = offset + chunk.chars().take_while(|c| c.is_whitespace()).count();
            offset += chunk.chars().count();
            if !chunk.trim().is_empty() {
                result.push(Passage {
                    source: source.into(),
                    name: name.into(),
                    hash: hash.clone(),
                    start,
                    text: chunk.trim().into(),
                })
            }
        }
    }
    result
}
// Some PDFs have a newline between individual letters. Merge adjacent lines
// into verbatim windows but keep section numbers addressable. Table rows in
// office documents remain independent.
fn pdf_windows(rows: Vec<Passage>, text: &str) -> Vec<Passage> {
    let mut out: Vec<Passage> = vec![];
    let chars: Vec<_> = text.chars().collect();
    for row in rows {
        let end = row.start + row.text.chars().count();
        if let Some(last) = out.last_mut()
            && !section_number(&row.text)
            && !section_number(&last.text)
            && end - last.start <= 400
        {
            last.text = chars[last.start..end].iter().collect();
        } else {
            out.push(row)
        }
    }
    out
}
fn section_number(s: &str) -> bool {
    s.contains('.')
        && s.split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
}

fn scope_rows(rows: &[Passage], flow: &inventory::Flow) -> BTreeSet<usize> {
    let label = flow.section.rsplit('/').next().unwrap_or("").trim();
    let mut selected = BTreeSet::new();
    if label.is_empty() {
        return selected;
    }
    let numeric = section_number(label);
    for (start, row) in rows.iter().enumerate() {
        if !row.text.eq_ignore_ascii_case(label) {
            continue;
        }
        // Search each occurrence. A table of contents often repeats headings.
        let mut end = start + 1;
        while let Some(next) = rows.get(end) {
            if numeric {
                if section_number(&next.text) && !next.text.starts_with(&format!("{label}.")) {
                    break;
                }
            } else if end > start + 1
                && (next.text.eq_ignore_ascii_case(label)
                    || rows
                        .get(end + 1)
                        .is_some_and(|p| p.text.to_lowercase().starts_with("objective:")))
            {
                break;
            }
            if end - start >= 200 {
                break;
            }
            end += 1;
        }
        selected.extend(start..end);
    }
    selected
}

fn terms(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.chars().count() > 3)
        .map(str::to_lowercase)
        .collect()
}
fn rank(rows: &[Passage], hint: &str) -> Vec<usize> {
    let words = terms(hint);
    let mut weights = vec![0; rows.len()];
    for (i, p) in rows.iter().enumerate() {
        let hits = terms(&p.text).intersection(&words).count();
        if hits == 0 {
            continue;
        }
        for (j, w) in weights
            .iter_mut()
            .enumerate()
            .take(i + 5)
            .skip(i.saturating_sub(1))
        {
            *w = (*w).max(hits * 6 - i.abs_diff(j));
        }
    }
    let mut order: Vec<_> = (0..rows.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(weights[*i]));
    order
}
fn select(rows: &[Passage], hint: &str, used: &mut BTreeSet<usize>, limit: usize) {
    let mut left = limit;
    for i in rank(rows, hint) {
        if used.contains(&i) {
            continue;
        }
        let cost = rows[i].text.len() + 45;
        if cost <= left {
            used.insert(i);
            left -= cost
        }
        if left < 46 {
            break;
        }
    }
}

struct Draft<'a, 'r> {
    id: &'a str,
    title: &'a str,
    language: &'a str,
    revision: i64,
    rows: Vec<Passage>,
    selected: BTreeSet<usize>,
    /// The rows the work is read from. The others only tell who does it and with what.
    own: BTreeSet<usize>,
    warnings: Vec<String>,
    scope: Value,
    rules: &'a detail_steps::Rules<'r>,
}

const INVALID_GRAPH: &str = "Ogiltigt detaljförslag för ";

pub(super) fn invalid_graph(error: &str) -> bool {
    error.starts_with(INVALID_GRAPH)
}

impl Draft<'_, '_> {
    /// Gives the graph its source ranges, stable relation ids and revision, and refuses
    /// anything that cites a passage the model was not shown.
    fn build(&self, answer: &Value) -> Result<Value, &'static str> {
        let mut answer = answer.clone();
        let mut evidence = BTreeSet::new();
        for group in ["activities", "gateways", "objects", "relations"] {
            for item in list(&answer, group) {
                if list(item, "evidence").is_empty() {
                    return Err("missing-evidence");
                }
                for id in list(item, "evidence") {
                    let id = id.as_str().ok_or("unknown-reference")?;
                    let i = id
                        .strip_prefix('s')
                        .and_then(|v| v.parse::<usize>().ok())
                        .filter(|i| self.selected.contains(i))
                        .ok_or("unknown-reference")?;
                    evidence.insert(i);
                }
            }
        }
        for o in list(&answer, "objects") {
            if o["type"] == "requirement" {
                let statement = field(o, "statement");
                let quotes = list(o, "evidence")
                    .iter()
                    .filter_map(|s| s.as_str()?.strip_prefix('s')?.parse::<usize>().ok())
                    .map(|i| self.rows[i].text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ");
                let compact = detail_steps::letters;
                if statement.trim().is_empty() || !compact(&quotes).contains(&compact(statement)) {
                    return Err("unsupported-statement");
                }
            }
        }
        if let Some(edges) = answer["relations"].as_array_mut() {
            for e in edges {
                // Inserting an earlier edge must not renumber the rest.
                let key = json!([e["from"], e["type"], e["to"], e["condition"]]);
                e["id"] = format!("edge-{}", &super::store::digest(&key.to_string())[..20]).into();
            }
        }
        let sources: Vec<_> = evidence
            .into_iter()
            .map(|i| self.rows[i].reference(&format!("s{i}")))
            .collect();
        let mut questions = list(&answer, "questions").to_vec();
        let mut ask = |question: String| {
            questions.push(json!({"target":self.id,"field":"evidence","question":question}));
        };
        self.warnings.iter().cloned().for_each(&mut ask);
        if list(&answer, "activities").is_empty() {
            ask(format!("{} – saknar belagd aktivitet", self.title));
        }
        for (i, q) in questions.iter_mut().enumerate() {
            q["id"] = format!("question-{i}").into();
        }
        let p = json!({
            "schemaVersion":1,"processId":self.id,"revision":self.revision,
            "language":self.language,"title":self.title,"activities":answer["activities"],
            "gateways":answer["gateways"],"objects":answer["objects"],
            "relations":answer["relations"],"sources":sources,"openQuestions":questions
        });
        proposal::validate(&p)?;
        Ok(p)
    }

    async fn ask<P: LlmProvider>(&self, q: &Questions<'_, P>) -> Result<Value, String> {
        let meta = tokio::time::timeout(
            Duration::from_secs(3),
            q.provider.reasoning_metadata(&q.agent.model),
        )
        .await
        .unwrap_or_default();
        let effort = small_question_effort(supported(q.agent.effort_for(q.role), &meta), &meta);
        let shown: Vec<_> = self.selected.iter().copied().collect();
        let chain = Asker {
            q,
            process: self.id,
            title: self.title,
            language: self.language,
            revision: self.revision,
            effort,
            lighter: list(&meta, "supportedReasoningEfforts")
                .iter()
                .any(|v| v == "minimal")
                .then_some("minimal"),
            looked_up: list(&meta, "supportedReasoningEfforts")
                .iter()
                .any(|v| v == "off")
                .then_some("off"),
            hints: self.scope.clone(),
            rules: self.rules,
            own: self.own.iter().map(|i| format!("s{i}")).collect(),
            passages: shown
                .iter()
                .map(|i| detail_steps::Passage {
                    id: format!("s{i}"),
                    document: self.rows[*i].name.clone(),
                    text: self.rows[*i].text.clone(),
                })
                .collect(),
        }
        .run()
        .await?;
        self.build(&detail_steps::graph(self.id, self.language, &chain))
            .map_err(|error| format!("{INVALID_GRAPH}{} ({}) – {error}", self.title, self.id))
    }
}

/// Small closed questions are asked at low. More effort spent the whole answer on
/// thinking without a better result (K05.7B). A lower choice of the user's is kept.
pub(super) fn small_question_effort<'a>(chosen: Option<&'a str>, meta: &Value) -> Option<&'a str> {
    let low = list(meta, "supportedReasoningEfforts")
        .iter()
        .any(|v| v == "low");
    if low && matches!(chosen, Some("medium" | "high" | "xhigh" | "max")) {
        return Some("low");
    }
    chosen
}

type Selection = (Vec<Passage>, BTreeSet<usize>, BTreeSet<usize>, Vec<String>);
fn gather(
    job: &Job,
    view: &super::RunView,
    entry: &Value,
    inventory: &[inventory::Inventoried],
    extra: &[String],
) -> Result<Selection, String> {
    let uuid = |s: &str| Uuid::parse_str(s).map_err(|e| e.to_string());
    let manifest = ims_sources::load_manifest(
        &job.data,
        uuid(&view.project_id)?,
        uuid(&view.source_manifest_id)?,
    )?;
    let flow = inventory
        .iter()
        .flat_map(|s| &s.flows)
        .find(|f| entry["flowId"] == f.id)
        .ok_or("flow not inventoried")?;
    let hint = format!(
        "{} {} {} {}",
        field(entry, "name"),
        flow.section,
        flow.name,
        flow.steps.join(" ")
    );
    let mut wanted: Vec<_> = list(entry, "sourceIds")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for id in extra {
        if !wanted.contains(&id.as_str()) {
            wanted.push(id)
        }
    }
    for source in inventory {
        if wanted.len() < 10
            && !wanted.contains(&source.source_id.as_str())
            && flow.documents.iter().any(|d| {
                !d.name.trim().is_empty()
                    && source.name.to_lowercase().contains(&d.name.to_lowercase())
            })
        {
            wanted.push(&source.source_id);
        }
    }
    if wanted.len() > 12 {
        return Err("narrow source selection".into());
    }
    // Put the inventoried flow document first even when sourceIds starts with an appendix.
    if let Some(index) = wanted.iter().position(|id| {
        inventory
            .iter()
            .any(|s| s.source_id == *id && s.flows.contains(flow))
    }) {
        wanted.swap(0, index);
    }
    let mut all = vec![];
    let mut used = BTreeSet::new();
    let mut own = BTreeSet::new();
    let mut warnings = vec![];
    for id in wanted {
        let source = manifest
            .sources
            .iter()
            .find(|s| s.source_id.to_string() == id)
            .ok_or("source outside manifest")?;
        if source.status != "readable" {
            warnings.push(format!("{} – {}", source.name, source.status));
            continue;
        }
        if !inventory.iter().any(|s| s.source_id == id) {
            return Err("source not inventoried".into());
        }
        let text = ims_sources::source_text(&job.data, &manifest, source.source_id)?;
        let mut rows = passages(id, &source.name, &text);
        if source.name.to_lowercase().ends_with(".pdf") {
            rows = pdf_windows(rows, &text)
        }
        let primary = all.is_empty();
        let size: usize = rows.iter().map(|r| r.text.len() + 46).sum();
        let whole = size <= 16000;
        let scoped = if primary {
            scope_rows(&rows, flow)
        } else {
            BTreeSet::new()
        };
        let mut chosen = BTreeSet::new();
        if scoped.is_empty() {
            select(
                &rows,
                &hint,
                &mut chosen,
                if primary { 16000 } else { 1200 },
            );
        } else {
            let mut left = 16000;
            for i in rank(&rows, &hint) {
                let cost = rows[i].text.len() + 45;
                if scoped.contains(&i) && cost <= left {
                    chosen.insert(i);
                    left -= cost;
                }
            }
        }
        if primary {
            own = chosen.clone();
            // Tables of roles and documents often stand outside the section: a short
            // document is shown whole, a long one where it speaks of the same things.
            select(&rows, &hint, &mut chosen, if whole { size } else { 3000 });
        }
        used.extend(chosen.into_iter().map(|i| i + all.len()));
        all.extend(rows);
    }
    Ok((all, used, own, warnings))
}

/// The activities and business objects that break a naming rule of the method. Without an answer from modelM8
/// there are none: the review of the draft judges the same names again.
pub(super) async fn broken_names<B: super::gate::Backend>(
    backend: &B,
    titles: Vec<Value>,
    language: &str,
    timeout: Duration,
) -> Vec<(String, String)> {
    let issues = super::names::check(backend, titles, language, timeout).await;
    let value = |i: &Value| {
        [
            "status-echo",
            "document-as-object",
            "title-length",
            "title-verb-form",
        ]
        .contains(&field(i, "rule"))
    };
    issues
        .unwrap_or_default()
        .iter()
        .filter(|i| value(i))
        .map(|i| (field(i, "title").into(), field(i, "rule").into()))
        .collect()
}

pub(super) fn same_extras(
    store: &super::store::Store,
    run: &str,
    process: &str,
    extra: &[String],
) -> bool {
    store
        .ims_result(run, &format!("draft-input/{process}"))
        .ok()
        .flatten()
        .is_some_and(|r| r.payload["extra"] == json!(extra))
}

pub(super) async fn generate<P: LlmProvider>(
    job: &Job,
    provider: &P,
    process: &str,
    extra: &[String],
    rules: &detail_steps::Rules<'_>,
) -> Result<Value, String> {
    let store = &job.store;
    let run = &job.run_id;
    let err = |e: super::StoreError| e.to_string();
    if !store.detail_enabled(run).map_err(err)? || extra.len() > 6 {
        return Err("detail generation not enabled or too many sources".into());
    }
    store.require_inventory(run).map_err(err)?;
    let view = store.view(run).map_err(err)?.ok_or("missing run")?;
    let register = context::register_value(store, &view).ok_or("record register first")?;
    let inventory = store.inventory(run).map_err(err)?;
    if let Some(reason) = inventory::register_error(&register, &inventory) {
        return Err(reason);
    }
    let split = store
        .active_work_item(run)
        .map_err(err)?
        .filter(|a| a.id == process && a.form == "detail")
        .and_then(|a| {
            let parent = a.parent?;
            let mut entry = list(&register, "processes")
                .iter()
                .find(|p| p["id"] == parent && p["kind"] == "detail")?
                .clone();
            entry["id"] = json!(process);
            entry["name"] = json!(a.name);
            Some(entry)
        });
    let entry = list(&register, "processes")
        .iter()
        .find(|p| p["id"] == process && p["kind"] == "detail")
        .or(split.as_ref())
        .ok_or("unknown detail")?;
    let language = register["language"]
        .as_str()
        .ok_or("missing register language")?;
    // Also after one that no longer holds, such as a draft made before the register changed.
    let base = store
        .ims_result(run, &format!("ims-v1/{process}"))
        .map_err(err)?
        .map_or(0, |s| s.version);
    let (rows, selected, own, warnings) = gather(job, &view, entry, &inventory, extra)?;
    let flow = inventory
        .iter()
        .flat_map(|s| &s.flows)
        .find(|f| entry["flowId"] == f.id)
        .ok_or("flow not inventoried")?;
    let draft = Draft {
        scope: json!({"section":flow.section,"name":field(entry,"name"),"stepHints":flow.steps,
            "startHint":flow.start,"endHint":flow.end}),
        id: process,
        title: field(entry, "name"),
        language,
        revision: base + 1,
        rows,
        selected,
        own,
        warnings,
        rules,
    };
    let q = Questions {
        provider,
        job,
        agent: &view.agent,
        // The same work whenever it is done: most drafts are made during the build.
        role: "design",
    };
    let p = if draft.selected.is_empty() {
        draft.build(
            &json!({"activities":[],"objects":[],"relations":[],"gateways":[],"questions":[]}),
        )?
    } else {
        draft.ask(&q).await?
    };
    if job.cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    let latest = store.view(run).map_err(err)?.ok_or("missing run")?;
    if latest.agent != view.agent
        || context::register_value(store, &latest).as_ref() != Some(&register)
    {
        return Err("configuration or register changed".into());
    }
    let hash = store
        .save_proposal(&job.data, run, job.epoch, &p)
        .map_err(err)?;
    store
        .save_draft_input(
            run,
            job.epoch,
            process,
            &json!({"extra":extra,"entry":entry,"manifest":view.source_manifest_id}),
        )
        .map_err(err)?;
    Ok(
        json!({"name":format!("ims-v1/{process}"),"revision":base+1,"fingerprint":hash,"activities":list(&p,"activities").len(),"openQuestions":p["openQuestions"]}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(text: &str) -> Draft<'static, 'static> {
        let rows = passages("source", "Test", text);
        Draft {
            id: "p1",
            title: "Registrera anmälan",
            language: "sv_SE",
            revision: 1,
            selected: (0..rows.len()).collect(),
            own: (0..rows.len()).collect(),
            rows,
            warnings: vec![],
            scope: Value::Null,
            rules: &|_, _| Box::pin(async { vec![] }),
        }
    }
    const EXAMPLE: &str = "Handläggaren registrerar anmälan i Ärendeportalen inom två arbetsdagar efter mottagandet.\nFölj registreringsföreskriften. Vid behov finns en lathund för registrering.";
    #[test]
    fn resolves_real_section_after_contents_and_preserves_partial_work() {
        let text = "3.4\nContents\n3.5\nNext\n3.4\n3.4.1\nRegistrera\nC\nhange\n3.5\nOther";
        let rows = pdf_windows(passages("s", "test.pdf", text), text);
        let flow = inventory::Flow {
            section: "3.4".into(),
            id: "flow".into(),
            name: "Test".into(),
            start: "".into(),
            end: "".into(),
            steps: vec![],
            documents: vec![],
            roles: vec![],
        };
        let chosen = scope_rows(&rows, &flow);
        assert!(
            chosen
                .iter()
                .any(|i| rows[*i].text == "Registrera\nC\nhange")
        );
        assert!(!chosen.iter().any(|i| rows[*i].text.contains("Other")));
    }

    #[test]
    fn quoted_rows_include_repeated_headings_and_unicode_offsets() {
        let text = "📜\nPolicy\nA | Beslut\nPolicy\nB | Beslut";
        let d = sample(text);
        let mut selected = BTreeSet::new();
        select(&d.rows, "Policy", &mut selected, 120);
        assert_eq!(selected, BTreeSet::from([1, 3]));
        assert_eq!(d.rows[3].start, 20);
        for p in d.rows {
            assert_eq!(
                text.chars()
                    .skip(p.start)
                    .take(p.text.chars().count())
                    .collect::<String>(),
                p.text
            );
        }
    }

    #[test]
    fn a_requirement_keeps_the_words_of_the_source() {
        let rule = "Do not release without approval except for incidents.";
        let d = sample(rule);
        let mut answer = json!({"activities":[{"id":"a1","title":"Release","evidence":["s0"]}],"gateways":[],
            "objects":[{"id":"k","type":"requirement","title":"Approval","statement":rule,"evidence":["s0"]}],
            "relations":[{"from":"k","to":"a1","type":"CONTROLS","evidence":["s0"]}],"questions":[]});
        assert_eq!(d.build(&answer).unwrap()["objects"][0]["statement"], rule);
        answer["objects"][0]["statement"] = "Release without approval".into();
        assert_eq!(d.build(&answer).unwrap_err(), "unsupported-statement");
        answer["objects"][0]["statement"] = rule.into();
        answer["relations"][0]["evidence"] = json!(["s12"]);
        assert_eq!(d.build(&answer).unwrap_err(), "unknown-reference");
    }

    #[test]
    fn small_questions_never_think_more_than_low() {
        let meta = json!({"supportedReasoningEfforts":["minimal","low","medium"]});
        assert_eq!(small_question_effort(Some("medium"), &meta), Some("low"));
        assert_eq!(
            small_question_effort(Some("minimal"), &meta),
            Some("minimal")
        );
        let other = json!({"supportedReasoningEfforts":["off","on"]});
        assert_eq!(small_question_effort(Some("on"), &other), Some("on"));
    }

    #[tokio::test]
    #[ignore = "local Ollama synthetic detail"]
    async fn live_detail_example() {
        let mut cfg =
            crate::integration_tests::test_config("http://127.0.0.1:11434", 5000, true, 1);
        cfg.ollama_model = std::env::var("JAINE_IMS_TEST_MODEL").unwrap();
        cfg.ollama_timeout_ms = 300000;
        let client = crate::ollama::OllamaClient::new(&cfg).unwrap();
        let agent = super::super::AgentChoice {
            provider: "ollama".into(),
            model: cfg.ollama_model,
            reasoning_effort: Some("medium".into()),
            reasoning_by_phase: Default::default(),
        };
        let job = super::super::structured::test_job(&agent);
        let q = Questions {
            provider: &client,
            job: &job,
            agent: &agent,
            role: "design",
        };
        let p = sample(EXAMPLE).ask(&q).await;
        for e in job.store.events_after(&job.run_id, 0, 20).unwrap().events {
            if e.kind == "structured.finished" {
                eprintln!(
                    "{} {} ms {} {:?}",
                    e.data["attempt"],
                    e.data["measured"]["wallMs"],
                    e.data["outcome"],
                    e.data["scope"]
                )
            }
        }
        let p = p.unwrap();
        eprintln!("{p}");
        assert_eq!(list(&p, "activities").len(), 1);
        for (typ, edge) in [
            ("role", "RACI_RESPONSIBLE"),
            ("application", "IS_USED_BY"),
            ("requirement", "CONTROLS"),
            ("core_document", "CONTROLS"),
            ("core_document", "IS_USED_BY"),
        ] {
            assert!(list(&p, "objects").iter().any(|o| o["type"] == typ
                && list(&p, "relations").iter().any(|e| e["from"] == o["id"]
                    && e["to"] == p["activities"][0]["id"]
                    && e["type"] == edge)));
        }
    }
}

/// Replay only a registered process from a development sample. The original
/// run is attached read-only. With JAINE_MODEL_M8_TEST_COMMAND the local review runs
/// too; no credentials are passed. JAINE_IMS_OUT keeps drafts and answers as files.
#[cfg(test)]
#[tokio::test]
#[ignore = "explicit frozen development sample and local Ollama required"]
async fn live_detail_replay() {
    use super::{AgentChoice, engine::Mode, store::Store};
    use rusqlite::params;
    let data = std::path::PathBuf::from(std::env::var("JAINE_IMS_DATA").unwrap());
    let old = std::env::var("JAINE_IMS_RUN").unwrap();
    // One process, or several separated by commas to compare their identities.
    let processes = std::env::var("JAINE_IMS_PROCESS").unwrap();
    let db = data
        .join("ims-runs/ims-runs.sqlite3")
        .canonicalize()
        .unwrap();
    let store = std::sync::Arc::new(Store::open_memory());
    let (project, manifest, agent, register): (String, String, String, String) = store
        .tx(|tx| {
            tx.execute(
                "ATTACH DATABASE ?1 AS sample",
                [format!("file:{}?mode=ro", db.display())],
            )?;
            Ok(tx.query_row(
                "SELECT project_id,source_manifest_id,agent,content FROM sample.runs
 JOIN sample.plan_evidence USING(run_id) JOIN sample.artifacts USING(run_id,artifact_id)
 WHERE run_id=?1 AND item_id='register'",
                [&old],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    let mut agent: AgentChoice = serde_json::from_str(&agent).unwrap();
    if let Ok(level) = std::env::var("JAINE_IMS_TEST_DESIGN") {
        assert!(crate::chat::valid_reasoning_effort(&level));
        agent.reasoning_by_phase.insert("design".into(), level);
    }
    assert_eq!(agent.provider, "ollama");
    let model = std::env::var("JAINE_IMS_TEST_MODEL").unwrap();
    // Another model than the run's, behind a server that speaks Ollama's protocol.
    let server = std::env::var("JAINE_IMS_TEST_URL").ok();
    if server.is_some() {
        agent.model = model;
    } else {
        assert_eq!(agent.model, model);
    }
    let (view, _) = store
        .create_configured(
            &project,
            "replay",
            &manifest,
            "ims-plan-v3",
            &agent,
            None,
            true,
        )
        .unwrap();
    let run = view.run_id;
    let epoch = store.claim(&run).unwrap();
    store
        .tx(|tx| {
            for (table, cols) in [
                (
                    "inventory_manifest",
                    "source_id,name,status,excluded_reason",
                ),
                ("source_progress", "source_id,upto,complete,failed"),
                ("flow_inventory", "source_id,name,flows,no_flows"),
            ] {
                let sql = format!(
                    "INSERT INTO {table}(run_id,{cols})
                SELECT ?1,{cols} FROM sample.{table} WHERE run_id=?2"
                );
                tx.execute(&sql, params![run, old])?;
            }
            Ok(())
        })
        .unwrap();
    let artifact = store
        .save_artifact(&run, epoch, "register", "register", &register, &json!([]))
        .unwrap();
    store
        .record_plan_evidence(&run, epoch, "register", &artifact.artifact_id)
        .unwrap();
    let mut job = Job {
        store,
        data,
        run_id: run,
        epoch,
        mode: Mode::Fresh,
        cancel: Default::default(),
    };
    let url = server.as_deref().unwrap_or("http://127.0.0.1:11434");
    let mut cfg = crate::integration_tests::test_config(url, 5000, true, 1);
    cfg.ollama_model = agent.model;
    cfg.ollama_timeout_ms = 300000;
    let client = crate::ollama::OllamaClient::new(&cfg).unwrap();
    if std::env::var_os("JAINE_IMS_TRANSLATE_ONLY").is_some() {
        assert_eq!(url, "http://127.0.0.1:11434");
        let run = &job.run_id;
        let store = &job.store;
        let process = &processes;
        let raw:String=store.tx(|tx|{
            tx.execute("INSERT INTO run_languages(run_id,languages) SELECT ?1,languages FROM sample.run_languages WHERE run_id=?2",params![run,old])?;
            tx.execute("INSERT INTO ims_detail_answers SELECT ?1,process,revision,stage,question,attempt,asked,answer,faults,done,at FROM sample.ims_detail_answers WHERE run_id=?2 AND process=?3 AND stage='translated'",params![run,old,process])?;
            tx.execute("INSERT INTO artifacts(artifact_id,run_id,name,kind,version,content,source_refs,at) SELECT lower(hex(randomblob(16))),?1,name,kind,version,content,source_refs,at FROM sample.artifacts WHERE run_id=?2 AND name LIKE 'ims-v1/%' AND name<>?3",params![run,old,format!("ims-v1/{process}")])?;
            Ok(tx.query_row("SELECT content FROM sample.artifacts WHERE run_id=?1 AND name=?2 ORDER BY version DESC LIMIT 1",params![old,format!("ims-v1/{process}")],|r|r.get(0))?)
        }).unwrap();
        let mut p: Value = serde_json::from_str(&raw).unwrap();
        let source_revision = p["revision"].as_i64().unwrap();
        p["revision"] = json!(1);
        store.save_proposal(&job.data, run, epoch, &p).unwrap();
        let cutoff=store.tx(|tx|Ok(tx.query_row("SELECT data FROM sample.events WHERE run_id=?1 AND kind='structured.finished' AND json_extract(data,'$.scope.processId')=?2 AND json_extract(data,'$.task')='translate' AND json_extract(data,'$.outputTruncated')=1 AND json_extract(data,'$.scope.revision')=?3 ORDER BY seq DESC LIMIT 1",params![old,process,source_revision],|r|r.get::<_,String>(0)).ok())).unwrap();
        let prior = usize::from(cutoff.is_some());
        if let Some(raw) = cutoff {
            let mut data: Value = serde_json::from_str(&raw).unwrap();
            data["scope"]["revision"] = json!(1);
            store
                .activity(run, epoch, "structured.finished", "Previous cutoff", data)
                .unwrap();
        }
        super::descriptions::prepare(&job, &client, process)
            .await
            .unwrap();
        assert!(!super::descriptions::incomplete(store, run, process));
        let (_, p) = store.active_proposal(run, process).unwrap().unwrap();
        for o in list(&p, "objects") {
            eprintln!("{} | {} | {}", o["type"], o["title"], o["titles"]);
        }
        if let Ok(out) = std::env::var("JAINE_IMS_OUT") {
            let kept = json!({"proposal":p,"unchanged":super::descriptions::unchanged(&p)});
            std::fs::write(out, kept.to_string()).unwrap();
        }
        for e in store.events_after(run, 0, 500).unwrap().events {
            if e.kind == "translation.kept" {
                eprintln!("{}", e.message);
            }
        }
        let count = || {
            store
                .events_after(run, 0, 500)
                .unwrap()
                .events
                .iter()
                .filter(|e| e.kind == "structured.finished")
                .count()
        };
        let first = count();
        super::descriptions::prepare(&job, &client, process)
            .await
            .unwrap();
        assert_eq!(first, count());
        eprintln!("Translation requests: {}, repeated: 0", first - prior);
        return;
    }
    // Resume goes on from the saved answers and asks the model for the rest, then translates
    // beside the other processes' drafts. CACHED_ONLY fails on the first unsaved question.
    let resume = std::env::var_os("JAINE_IMS_RESUME");
    if let Some(output) = resume
        .clone()
        .or_else(|| std::env::var_os("JAINE_IMS_CACHED_ONLY"))
    {
        let process = processes.as_str();
        job.store
            .tx(|tx| {
                tx.execute(
                    "INSERT INTO ims_detail_answers
                 SELECT ?1,process,revision,stage,question,attempt,asked,answer,faults,done,at
                 FROM sample.ims_detail_answers WHERE run_id=?2 AND process=?3",
                    params![job.run_id, old, process],
                )?;
                Ok(())
            })
            .unwrap();
        generate(&job, &client, process, &[], &|_, _| {
            Box::pin(async { vec![] })
        })
        .await
        .unwrap();
        let (_, proposal) = job
            .store
            .active_proposal(&job.run_id, process)
            .unwrap()
            .unwrap();
        std::fs::write(&output, proposal.to_string()).unwrap();
        if resume.is_some() {
            job.store
                .tx(|tx| {
                    tx.execute(
                        "INSERT INTO run_languages(run_id,languages)
                     SELECT ?1,languages FROM sample.run_languages WHERE run_id=?2",
                        params![job.run_id, old],
                    )?;
                    tx.execute(
                        "INSERT INTO artifacts(artifact_id,run_id,name,kind,version,content,source_refs,at)
                     SELECT lower(hex(randomblob(16))),?1,name,kind,version,content,source_refs,at
                     FROM sample.artifacts WHERE run_id=?2 AND name LIKE 'ims-v1/%' AND name<>?3",
                        params![job.run_id, old, format!("ims-v1/{process}")],
                    )?;
                    Ok(())
                })
                .unwrap();
            super::descriptions::prepare(&job, &client, process)
                .await
                .unwrap();
            let (_, proposal) = job
                .store
                .active_proposal(&job.run_id, process)
                .unwrap()
                .unwrap();
            std::fs::write(&output, proposal.to_string()).unwrap();
            for other in job.store.other_proposals(&job.run_id, process).unwrap() {
                for o in list(&other, "objects") {
                    let same = list(&proposal, "objects")
                        .iter()
                        .find(|mine| mine["type"] == o["type"] && mine["title"] == o["title"]);
                    if let Some(mine) = same {
                        eprintln!(
                            "shared {} | {} | {}",
                            o["title"], o["titles"], mine["titles"]
                        );
                    }
                }
            }
        }
        return;
    }
    let backend = match std::env::var("JAINE_MODEL_M8_TEST_COMMAND") {
        Ok(command) => Some(super::agent::RunBackend {
            reader: std::sync::Arc::new(
                crate::mcp::StdioManager::start(std::path::Path::new(&command), 60000)
                    .await
                    .unwrap(),
            ),
            writer: None,
            deleter: None,
        }),
        Err(_) => None,
    };
    for process in processes.split(',') {
        replay_one(&job, &client, backend.as_ref(), process).await;
        keep(&job, backend.as_ref(), process).await;
        // {"<process>":{"<id>":"<title>"}}: what a person or the agent corrects after the review.
        let fixes: Value = std::env::var("JAINE_IMS_CORRECT")
            .map_or(Value::Null, |v| serde_json::from_str(&v).unwrap());
        for (target, title) in fixes[process].as_object().into_iter().flatten() {
            let (_, _) = job
                .store
                .active_proposal(&job.run_id, process)
                .unwrap()
                .unwrap();
            let change = json!({"target":target,"field":"title","replacement":title});
            super::proposal_review::correct(&job, process, &change).unwrap();
            keep(&job, backend.as_ref(), process).await;
        }
    }
    if let Ok(name) = std::env::var("JAINE_IMS_DRAW") {
        return draw_replayed(&mut job, &client, &name, &processes).await;
    }
    // Identities and handovers are judged apart from the draft itself (K07 and K08).
    if std::env::var("JAINE_IMS_HANDOVERS").is_err() {
        return;
    }
    if processes.contains(',') {
        crate::ims_run::identity::resolve(&job, &client)
            .await
            .unwrap();
        let report = job.store.catalog(&job.run_id).unwrap();
        eprintln!("catalog {}", serde_json::to_string_pretty(&report).unwrap());
        for process in processes.split(',') {
            let card = job
                .store
                .ims_result(&job.run_id, &format!("card/{process}"))
                .unwrap()
                .unwrap();
            eprintln!("card {}", card.payload);
        }
        let report = crate::ims_run::handover_review::resolve(&job, &client)
            .await
            .unwrap();
        eprintln!(
            "handovers {}",
            serde_json::to_string_pretty(&report).unwrap()
        );
    }
}

/// Draws the replayed drafts in the test repository with this name, through the same gate as a
/// run. The repository is made the first time and found again in the journal after that.
#[cfg(test)]
async fn draw_replayed(
    job: &mut Job,
    client: &crate::ollama::OllamaClient,
    name: &str,
    processes: &str,
) {
    // Two languages when both are named: "en_GB,sv_SE", the default first.
    let locales: Vec<String> = std::env::var("JAINE_IMS_LOCALES")
        .unwrap_or_else(|_| "sv_SE".into())
        .split(',')
        .map(str::to_owned)
        .collect();
    job.store
        .tx(|tx| {
            let sql = "INSERT OR REPLACE INTO run_languages(run_id,languages) VALUES(?1,?2)";
            Ok(tx.execute(sql, [&job.run_id, &json!(locales).to_string()])?)
        })
        .unwrap();
    use super::gate::{Backend, Outcome, RunHandle};
    let command = std::env::var("JAINE_MODEL_M8_WRITE_COMMAND").unwrap();
    let manager = std::sync::Arc::new(
        crate::mcp::StdioManager::start(std::path::Path::new(&command), 420_000)
            .await
            .unwrap(),
    );
    let backend = super::agent::RunBackend {
        reader: manager.clone(),
        writer: Some(manager),
        deleter: None,
    };
    let file =
        std::path::PathBuf::from(std::env::var("JAINE_IMS_OUT").unwrap()).join("journal.json");
    let mut journal: Value = std::fs::read_to_string(&file).map_or_else(
        |_| json!({"name":name,"models":{}}),
        |t| serde_json::from_str(&t).unwrap(),
    );
    assert_eq!(journal["name"], name);
    let write =
        |j: &Value| std::fs::write(&file, serde_json::to_string_pretty(j).unwrap()).unwrap();
    write(&journal);
    if journal["repositoryId"].is_null() {
        let made = backend
            .call(
                "create_repository",
                json!({"name":name,"configuration":"standard-4.5",
                "defaultContent":false,"languages":locales.iter().enumerate().map(|(i, l)| {
                    let name = if l.starts_with("sv") { "Svenska" } else { "English" };
                    json!({"name":name,"locale":l,"default":i == 0})
                }).collect::<Vec<_>>()}),
            )
            .await
            .unwrap();
        let data = made.get("data").unwrap_or(&made);
        let id = ["repositoryId", "uuid"]
            .iter()
            .find_map(|k| data[*k].as_str());
        journal["repositoryId"] = json!(id.expect("the new repository has no id"));
        write(&journal);
    }
    let repo = journal["repositoryId"].as_str().unwrap().to_owned();
    assert!(
        job.store
            .view(&job.run_id)
            .unwrap()
            .unwrap()
            .mandate
            .is_none()
    );
    // A run without phases, so that the yes can be given without a whole pilot before it.
    job.store
        .tx(|tx| {
            let sql = "UPDATE runs SET instruction_version='replay' WHERE run_id=?1";
            Ok(tx.execute(sql, [&job.run_id])?)
        })
        .unwrap();
    job.epoch = super::tests::approve_writing(&job.store, &job.run_id, job.epoch, &repo);
    let handle = RunHandle {
        store: &job.store,
        backend: &backend,
        run_id: &job.run_id,
        epoch: job.epoch,
        call_timeout: Duration::from_secs(400),
    };
    let done = |o: Outcome| match o {
        Outcome::Done { result, .. } => match result {
            Value::String(text) => serde_json::from_str(&text).unwrap(),
            other => other,
        },
        Outcome::Refused { reason } => panic!("{reason}"),
        Outcome::Rejected { reason, .. } | Outcome::Unknown { reason, .. } => {
            panic!("not confirmed: {reason}")
        }
    };
    for process in processes.split(',') {
        let (_, p) = job
            .store
            .active_proposal(&job.run_id, process)
            .unwrap()
            .unwrap();
        if journal["models"][process]["modelId"].is_null() {
            let reply = backend
                .call("list_languages", json!({"repositoryId":repo}))
                .await
                .unwrap();
            let rows = reply.get("data").unwrap_or(&reply);
            let rows = rows
                .as_array()
                .or_else(|| rows["languages"].as_array())
                .unwrap();
            let language = ["uuid", "id", "languageId"]
                .iter()
                .find_map(|k| rows[0][*k].as_str())
                .expect("the new repository has no language");
            let args = json!({"title":p["title"],"repositoryId":repo,"languageId":language});
            let made = done(
                handle
                    .execute(
                        "create_process_model",
                        args.as_object().unwrap().clone(),
                        true,
                    )
                    .await,
            );
            let data = made.get("data").unwrap_or(&made);
            let id = ["modelId", "uuid", "id"]
                .iter()
                .find_map(|k| data[*k].as_str());
            journal["models"][process]["modelId"] = json!(id.expect("the new model has no id"));
            write(&journal);
        }
        let model = journal["models"][process]["modelId"]
            .as_str()
            .unwrap()
            .to_owned();
        super::descriptions::prepare(job, client, process)
            .await
            .unwrap();
        super::proposal_review::review(job, &backend, Duration::from_secs(60), process)
            .await
            .unwrap();
        for round in 1..=3 {
            let drawn = done(
                super::proposal_review::draw(&handle, process, &model)
                    .await
                    .unwrap(),
            );
            let data = drawn.get("data").unwrap_or(&drawn);
            eprintln!(
                "{process} round {round}: ok {} created {} findings {}",
                data["ok"], data["created"], data["findings"]
            );
            eprintln!("  descriptions written: {}", data["descriptions"]);
            journal["models"][process]["symbols"] = data["symbols"].clone();
            write(&journal);
            let args = json!({"repositoryId":repo,"modelId":model});
            let seen = backend.call("review_process_model", args).await.unwrap();
            let seen = match seen {
                Value::String(text) => serde_json::from_str(&text).unwrap(),
                other => other,
            };
            let described: Vec<_> = list(&seen["translations"], "untranslated")
                .iter()
                .filter(|u| u["kind"] == "description")
                .collect();
            eprintln!("  descriptions lacking a language: {}", json!(described));
        }
    }
}

#[cfg(test)]
async fn keep(job: &Job, backend: Option<&super::agent::RunBackend>, process: &str) {
    let Some(p) = job.store.active_proposal(&job.run_id, process).unwrap() else {
        return;
    };
    let review = match backend {
        Some(b) => super::proposal_review::review(job, b, Duration::from_secs(60), process)
            .await
            .unwrap(),
        None => Value::Null,
    };
    for f in list(&review, "findings") {
        eprintln!(
            "  {process} ! {} {} {} {}",
            f["severity"], f["code"], f["path"], f["observed"]
        );
    }
    if let Ok(folder) = std::env::var("JAINE_IMS_OUT") {
        let answers = job.store.detail_answers(&job.run_id, process).unwrap();
        for (name, value) in [
            ("proposal", &p.1),
            ("review", &review),
            ("answers", &answers),
        ] {
            std::fs::write(
                std::path::Path::new(&folder).join(format!("{process}.{name}.json")),
                serde_json::to_string_pretty(value).unwrap(),
            )
            .unwrap();
        }
    }
}

#[cfg(test)]
async fn replay_one(
    job: &Job,
    client: &crate::ollama::OllamaClient,
    backend: Option<&super::agent::RunBackend>,
    process: &str,
) {
    let rules = |titles: Vec<Value>,
                 language: String|
     -> std::pin::Pin<Box<dyn Future<Output = _> + Send + '_>> {
        Box::pin(async move {
            match backend {
                Some(b) => broken_names(b, titles, &language, Duration::from_secs(60)).await,
                None => vec![],
            }
        })
    };
    let extra: Vec<String> = std::env::var("JAINE_IMS_EXTRA")
        .map(|v| v.split(',').map(str::to_owned).collect())
        .unwrap_or_default();
    // A broken off replay goes on from what it had, as a run in JAIne does.
    let kept = std::env::var("JAINE_IMS_OUT")
        .ok()
        .map(|f| std::path::Path::new(&f).join(format!("{process}.answers.json")));
    if let Some(text) = kept.as_ref().and_then(|f| std::fs::read_to_string(f).ok()) {
        let rows: Vec<Value> = serde_json::from_str(&text).unwrap();
        for r in rows.iter().filter(|r| r["question"].is_string()) {
            let faults: Vec<String> = serde_json::from_value(r["faults"].clone()).unwrap();
            job.store
                .keep_detail_answer(
                    &job.run_id,
                    job.epoch,
                    super::store::proposals::DetailAnswer {
                        process,
                        revision: r["revision"].as_i64().unwrap(),
                        stage: field(r, "stage"),
                        question: field(r, "question"),
                        attempt: r["attempt"].as_i64().unwrap(),
                        asked: &r["asked"],
                        answer: &r["answer"],
                        // The fourth is the best of three, kept as settled.
                        done: faults.is_empty() || r["attempt"] == 4,
                        faults: &faults,
                    },
                )
                .unwrap();
        }
    }
    let result = generate(job, client, process, &extra, &rules).await;
    if let Some(f) = kept {
        let answers = job.store.detail_answers(&job.run_id, process).unwrap();
        std::fs::write(f, serde_json::to_string_pretty(&answers).unwrap()).unwrap();
    }
    for e in job.store.events_after(&job.run_id, 0, 500).unwrap().events {
        if e.kind == "structured.finished" && e.data["scope"]["processId"] == process {
            eprintln!(
                "{} attempt={} effort={} ms={} out={} outcome={} error={} truncated={}",
                e.data["scope"]["stage"],
                e.data["attempt"],
                e.data["requestedEffort"],
                e.data["measured"]["wallMs"],
                e.data["providerReported"]["outputTokens"],
                e.data["outcome"],
                e.data["scope"]["error"],
                e.data["outputTruncated"]
            )
        }
    }
    let summary = result.unwrap();
    let (_, p) = job
        .store
        .active_proposal(&job.run_id, process)
        .unwrap()
        .unwrap();
    let mut types = std::collections::BTreeMap::new();
    for o in list(&p, "objects") {
        *types.entry(field(o, "type")).or_insert(0) += 1;
    }
    let title = |id: &Value| {
        list(&p, "objects")
            .iter()
            .find(|o| o["id"] == *id)
            .map_or_else(|| "(val)".to_owned(), |o| field(o, "title").to_owned())
    };
    for a in list(&p, "activities") {
        let flow = |end: &str, other: &str| {
            list(&p, "relations")
                .iter()
                .filter(|r| r["type"] == "FLOW" && r[end] == a["id"])
                .map(|r| title(&r[other]))
                .collect::<Vec<_>>()
                .join(", ")
        };
        eprintln!(
            "  {process} [{}] -> {} -> [{}]",
            flow("to", "from"),
            field(a, "title"),
            flow("from", "to")
        );
    }
    for question in list(&p, "openQuestions") {
        eprintln!("  {process} ? {}", field(question, "question"));
    }
    eprintln!(
        "{process}: {} activities, {} citations, {} questions, objects {:?}",
        summary["activities"],
        list(&p, "sources").len(),
        list(&p, "openQuestions").len(),
        types
    );
    assert!(!list(&p, "activities").is_empty());
}
