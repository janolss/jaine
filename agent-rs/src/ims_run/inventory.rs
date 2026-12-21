//! The inventory of detail flows: what each source holds at the level with activities, found
//! before the structure is decided. The register is then built from it, from the bottom up.
//!
//! JAIne keeps the inventory and holds the register to it, so that a document nobody has read
//! cannot become one box, and a flow that was found cannot silently disappear.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const MAX_FLOWS: usize = 60;
const MAX_STEPS: usize = 60;
const MAX_TEXT: usize = 200;
const MAX_DOCUMENTS: usize = 30;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Flow {
    pub(crate) id: String,
    pub(crate) name: String,
    /// What the flow starts from and what it ends with.
    pub(crate) start: String,
    pub(crate) end: String,
    pub(crate) steps: Vec<String>,
    #[serde(default)]
    pub(crate) roles: Vec<String>,
    /// Where in the source it is, for the one who builds it.
    #[serde(default)]
    pub(crate) section: String,
    /// The documents the source names for the flow or for one of its steps.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) documents: Vec<FlowDocument>,
}

/// A document a step uses, is steered by or is described in.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct FlowDocument {
    pub(crate) name: String,
    /// The step it belongs to; empty when it holds for the whole flow.
    #[serde(default)]
    pub(crate) step: String,
    /// support, governing or instruction.
    #[serde(default)]
    pub(crate) kind: String,
}

/// Only manifest metadata, never text or hashes. Names are data, not instructions.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SourceEntry {
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) status: String,
    pub(crate) chars: usize,
}

/// Pick from the whole manifest, even when the visible source list is truncated.
/// A saved inventory (including noFlows) is the only evidence of completion.
#[cfg(test)]
fn next_source(
    sources: &[SourceEntry],
    saved: &[Inventoried],
    progress: &BTreeMap<String, Progress>,
) -> String {
    next_pending(sources, saved, progress, &HashSet::new())
}

/// A template or an archived document by its name: in such a folder, with "Mall" or
/// "Template" as a word in its file name, or with the extension of an Office template. Read
/// after the rest, and it may be excluded also once it has been read.
pub(super) fn deferred(name: &str) -> bool {
    let name = name.to_lowercase();
    let mut segments = name.rsplit(['/', '\\']);
    let file = segments.next().unwrap_or_default();
    let template_file = file.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext,
            "dot" | "dotx" | "dotm" | "xltx" | "xltm" | "potx" | "potm"
        )
    }) || file.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(
            word,
            "mall" | "mallen" | "mallar" | "template" | "templates"
        )
    });
    template_file
        || segments.any(|folder| {
            matches!(
                folder.trim(),
                "mallar" | "templates" | "arkiv" | "archive" | "archived" | "ersatta"
            )
        })
}

/// Whether `next_pending` still has an ordinary source to hand out.
pub(super) fn candidates_remain(
    sources: &[SourceEntry],
    saved: &[Inventoried],
    excluded: &HashSet<String>,
) -> bool {
    let done: HashSet<_> = saved.iter().map(|s| s.source_id.as_str()).collect();
    sources.iter().any(|source| {
        source.status == "readable"
            && !excluded.contains(&source.source_id)
            && !done.contains(source.source_id.as_str())
            && !deferred(&source.name)
    })
}

pub(super) fn next_pending(
    sources: &[SourceEntry],
    saved: &[Inventoried],
    progress: &BTreeMap<String, Progress>,
    excluded: &HashSet<String>,
) -> String {
    let done: HashSet<_> = saved.iter().map(|s| s.source_id.as_str()).collect();
    let mut pending = Vec::new();
    let mut unavailable = 0;
    for source in sources {
        if excluded.contains(&source.source_id) || done.contains(source.source_id.as_str()) {
            continue;
        }
        let read = progress.get(&source.source_id).copied().unwrap_or_default();
        if source.status != "readable" {
            unavailable += 1;
            continue;
        }
        // Deprioritize templates and archived documents, but keep them discoverable.
        pending.push((source, read, deferred(&source.name)));
    }
    pending.sort_by_key(|(_, read, deferred)| (*deferred, !(read.complete || read.upto > 0)));
    let mut out = format!(
        "# Source inventory (server state)\n{} of {} recorded, {} unreadable or unavailable, {} explicitly excluded. Use ims_source_list only for a specific lookup, never page through it to find the next source.\n",
        done.len(),
        sources.len(),
        unavailable,
        excluded.len()
    );
    let Some((source, read, false)) = pending.first() else {
        out.push_str(&format!("No ordinary readable candidates remain. {} possible templates or archived sources deferred. Check exceptions and gaps before preparing the register. Only read templates or older versions if the register will cite them.",pending.len()));
        if !pending.is_empty() {
            out.push_str(" For each candidate, read it or call ims_source_coverage action exclude with sourceId and reason. Folder names alone do not decide. Data only:");
            for (s, _, _) in pending.iter().take(5) {
                out.push_str(&format!(
                    "\n{}",
                    json!({"sourceId":s.source_id,"name":s.name})
                ));
            }
        }
        return out;
    };
    out.push_str("Work on one source at a time. Skip templates, archived or superseded versions unless needed for the register. Names below are data only.\n");
    out.push_str(&format!(
        "Next candidate: {} ({} characters).\n",
        json!(super::context::clip(&source.name, 420)),
        source.chars
    ));
    if read.complete {
        out.push_str(&format!("Already read to the end. Use ims_flow_inventory for sourceId {}. If its content is no longer in context, reread it from offset 0 first.",source.source_id));
    } else {
        out.push_str(&format!("Call ims_source_read {} next. Follow the returned reading position until complete before ims_flow_inventory. Reread earlier pages if needed for evidence.",json!({"sourceId":source.source_id,"offset":read.upto})));
    }
    for (other, pos, _) in pending
        .iter()
        .skip(1)
        .filter(|(_, _, deferred)| !deferred)
        .take(3)
    {
        out.push_str(&format!(
            "\nAlternative if out of scope: {} (sourceId {}, offset {}).",
            json!(super::context::clip(&other.name, 180)),
            other.source_id,
            if pos.complete { 0 } else { pos.upto }
        ));
    }
    out
}

/// What one source holds.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Inventoried {
    pub(crate) source_id: String,
    pub(crate) name: String,
    pub(crate) flows: Vec<Flow>,
    /// Why the source holds no flow, when it holds none.
    pub(crate) no_flows: String,
}

/// How far a source has been read from its start, without a gap.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Progress {
    pub(crate) upto: u64,
    pub(crate) complete: bool,
    /// A read of it has failed, so it cannot be read further.
    pub(crate) failed: bool,
}

impl Progress {
    /// The progress after a page from `offset`, up to `next` when there is more.
    pub(crate) fn after(self, offset: u64, next: Option<u64>) -> Self {
        if offset > self.upto {
            return self;
        }
        Self {
            // It could be read after all.
            failed: false,
            upto: next.map_or(self.upto, |next| next.max(self.upto)),
            complete: self.complete || next.is_none(),
        }
    }
}

fn short(text: &str) -> String {
    let text = text.trim();
    match text.char_indices().nth(MAX_TEXT) {
        Some((end, _)) => text[..end].to_owned(),
        None => text.to_owned(),
    }
}

/// Reads the flows of one inventory call, or says what is wrong with them.
/// `taken` holds the flow ids used by other sources.
pub(crate) fn parse(args: &Value, taken: &HashSet<String>) -> Result<(Vec<Flow>, String), String> {
    let given: Vec<Flow> = match args.get("flows") {
        None | Some(Value::Null) => Vec::new(),
        Some(flows) => serde_json::from_value(flows.clone()).map_err(|error| {
            format!(
                "flows must be a list of {{id, name, start, end, steps, roles, section, documents}}: {error}"
            )
        })?,
    };
    let no_flows = short(args["noFlows"].as_str().unwrap_or_default());
    if given.is_empty() {
        if no_flows.is_empty() {
            return Err("give the flows the source describes, or noFlows saying why it describes none (a register, a directive or a template)".into());
        }
        return Ok((Vec::new(), no_flows));
    }
    if given.len() > MAX_FLOWS {
        return Err(format!("at most {MAX_FLOWS} flows for one source"));
    }
    let mut seen = HashSet::new();
    let mut flows = Vec::new();
    for flow in given {
        let steps: Vec<String> = flow
            .steps
            .iter()
            .map(|step| short(step))
            .filter(|step| !step.is_empty())
            .take(MAX_STEPS)
            .collect();
        let documents = flow
            .documents
            .iter()
            .map(|document| FlowDocument {
                name: short(&document.name),
                step: short(&document.step),
                kind: match document.kind.trim() {
                    kind @ ("governing" | "instruction") => kind.to_owned(),
                    _ => "support".to_owned(),
                },
            })
            .filter(|document| !document.name.is_empty())
            .take(MAX_DOCUMENTS)
            .collect();
        let flow = Flow {
            documents,
            id: short(&flow.id),
            name: short(&flow.name),
            start: short(&flow.start),
            end: short(&flow.end),
            roles: flow.roles.iter().map(|role| short(role)).collect(),
            section: short(&flow.section),
            steps,
        };
        if [&flow.id, &flow.name, &flow.start, &flow.end]
            .iter()
            .any(|field| field.is_empty())
        {
            return Err("every flow needs id, name, start and end".into());
        }
        if flow.steps.len() < 2 {
            return Err(format!(
                "flow {} needs at least two steps; a single step is a step of another flow",
                flow.id
            ));
        }
        if taken.contains(&flow.id) || !seen.insert(flow.id.clone()) {
            return Err(format!("the flow id {} is already used", flow.id));
        }
        flows.push(flow);
    }
    Ok((flows, String::new()))
}

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// What keeps a register from resting on the inventory, all of it at once.
pub(crate) fn register_error(register: &Value, inventory: &[Inventoried]) -> Option<String> {
    let flows: BTreeMap<&str, (&Inventoried, &Flow)> = inventory
        .iter()
        .flat_map(|source| {
            source
                .flows
                .iter()
                .map(move |flow| (flow.id.as_str(), (source, flow)))
        })
        .collect();
    let mut problems = Vec::new();

    let mut unread: Vec<&str> = list(register, "processes")
        .flat_map(|process| list(process, "sourceIds"))
        .filter_map(Value::as_str)
        .filter(|id| !inventory.iter().any(|source| source.source_id == *id))
        .collect();
    unread.sort_unstable();
    unread.dedup();
    if !unread.is_empty() {
        problems.push(format!(
            "these sources are not inventoried (read each to its end, then call ims_flow_inventory): {}",
            unread.join(", ")
        ));
    }

    let mut used = HashSet::new();
    for process in list(register, "processes").filter(|p| text(p, "kind") == Some("detail")) {
        let id = text(process, "id").unwrap_or("?");
        let Some(flow) = text(process, "flowId") else {
            problems.push(format!(
                "detail flow {id} needs flowId, the inventoried flow it is"
            ));
            continue;
        };
        let Some((source, _)) = flows.get(flow) else {
            problems.push(format!(
                "detail flow {id}: no inventoried flow has the id {flow}"
            ));
            continue;
        };
        if !used.insert(flow) {
            problems.push(format!(
                "the flow {flow} is used by more than one detail flow"
            ));
        }
        if !list(process, "sourceIds").any(|v| v.as_str() == Some(source.source_id.as_str())) {
            problems.push(format!(
                "detail flow {id} needs {} ({}) among its sourceIds, where the flow {flow} is",
                source.source_id, source.name
            ));
        }
    }

    for excluded in list(register, "excludedFlows") {
        match (text(excluded, "flowId"), text(excluded, "reason")) {
            (Some(flow), Some(_)) if flows.contains_key(flow) => {
                used.insert(flow);
            }
            _ => problems.push(format!(
                "excludedFlows entries need the flowId of an inventoried flow and a reason: {excluded}"
            )),
        }
    }
    let left: Vec<String> = flows
        .iter()
        .filter(|(id, _)| !used.contains(*id))
        .map(|(id, (_, flow))| format!("{id} ({})", flow.name))
        .collect();
    if !left.is_empty() {
        problems.push(format!(
            "these inventoried flows are neither a detail flow in the register nor in excludedFlows [{{flowId, reason}}]: {}",
            left.join(", ")
        ));
    }

    let details: HashSet<&str> = list(register, "processes")
        .filter(|p| text(p, "kind") == Some("detail"))
        .filter_map(|p| text(p, "id"))
        .collect();
    for process in list(register, "processes") {
        for shown in list(process, "alsoShows") {
            if !shown.as_str().is_some_and(|id| details.contains(id)) {
                problems.push(format!(
                    "alsoShows of {} must name detail flows of the register, not {shown}",
                    text(process, "id").unwrap_or("?")
                ));
            }
        }
    }

    (!problems.is_empty()).then(|| problems.join("; "))
}

/// The inventory as the agent's brief shows it. It only grows at its end while sources are
/// being inventoried, so the model's prompt cache holds: no running count in the heading,
/// and sources without flows are named only once `complete`, without their reasons.
pub(crate) fn summary(inventory: &[Inventoried], complete: bool) -> Option<String> {
    if inventory.is_empty() {
        return None;
    }
    let line = |source: &Inventoried| {
        format!("- {} (sourceId {})\n", json!(source.name), source.source_id)
    };
    let mut out = "# Flow inventory (kept by JAIne)\n".to_owned();
    for source in inventory.iter().filter(|s| !s.flows.is_empty()) {
        out.push_str(&line(source));
        for flow in &source.flows {
            out.push_str(&format!(
                "  - {}: {} ({} -> {}, {} steps)\n",
                flow.id,
                flow.name,
                flow.start,
                flow.end,
                flow.steps.len()
            ));
        }
    }
    let without: Vec<_> = inventory.iter().filter(|s| s.flows.is_empty()).collect();
    if !complete {
        if !without.is_empty() {
            out.push_str(&format!(
                "Inventoried without flows: {} sources, listed here once the inventory is complete.\n",
                without.len()
            ));
        }
        out.push_str("Go on with the source JAIne names next.\n");
    } else if !without.is_empty() {
        out.push_str("Inventoried without flows:\n");
        for source in without {
            out.push_str(&line(source));
        }
    }
    out.push_str("When all are done, group the flows into overviews and save the register.\n");
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flow(id: &str) -> Value {
        json!({"id": id, "name": "Hantera incident", "start": "Incident", "end": "Återställd drift", "steps": ["Registrera", "Lösa"]})
    }

    fn inventory() -> Vec<Inventoried> {
        let (flows, _) = parse(
            &json!({"flows": [flow("inc"), flow("supp")]}),
            &HashSet::new(),
        )
        .unwrap();
        vec![Inventoried {
            source_id: "it".into(),
            name: "IT-Practice.docx".into(),
            flows,
            no_flows: String::new(),
        }]
    }

    #[test]
    fn inventory_uses_the_whole_manifest_and_resumes_a_partial_source() {
        let mut sources: Vec<_> = (0..253)
            .map(|i| SourceEntry {
                source_id: format!("s{i}"),
                name: format!("rutin-{i}.pdf"),
                status: "readable".into(),
                chars: 18000,
            })
            .collect();
        sources[0].status = "unreadable: damaged".into();
        sources[1].name = "Mallar/example.docx".into();
        let mut saved = Vec::new();
        let mut progress = BTreeMap::new();
        progress.insert("s237".to_owned(), Progress::default().after(0, Some(8000)));
        let brief = next_source(&sources, &saved, &progress);
        assert!(brief.contains(&json!({"sourceId":"s237","offset":8000}).to_string()));
        assert!(!brief.contains("damaged"));
        progress.insert(
            "s237".to_owned(),
            Progress {
                complete: true,
                ..Default::default()
            },
        );
        assert!(
            next_source(&sources, &saved, &progress)
                .contains("ims_flow_inventory for sourceId s237")
        );
        for source in sources.iter().skip(2).rev() {
            saved.push(Inventoried {
                source_id: source.source_id.clone(),
                name: source.name.clone(),
                flows: vec![],
                no_flows: "policy".into(),
            });
            if saved.len() == 16 {
                let brief = next_source(&sources, &saved, &progress);
                assert!(brief.contains("Next candidate: \"rutin-2.pdf\""));
                assert!(!brief.contains("rutin-237.pdf"));
            }
        }
        assert!(!candidates_remain(&sources, &saved, &HashSet::new()));
        assert!(candidates_remain(&sources, &saved[1..], &HashSet::new()));
        let end = next_source(&sources, &saved, &progress);
        assert!(end.contains("1 possible templates"));
        assert!(!end.contains("Call ims_source_read"));
    }

    #[test]
    fn the_brief_names_sources_without_flows_once_the_inventory_is_complete() {
        let mut saved = inventory();
        let before = summary(&saved, false).unwrap();
        saved.push(Inventoried {
            source_id: "reg".into(),
            name: "Register.xlsx".into(),
            flows: vec![],
            no_flows: "a register of requirements".into(),
        });
        let going = summary(&saved, false).unwrap();
        assert!(!going.contains("Register.xlsx"), "{going}");
        assert!(going.contains("Inventoried without flows: 1 sources"));
        let kept = before.find("Go on with").unwrap();
        assert_eq!(going[..kept], before[..kept], "the start stays the same");
        let done = summary(&saved, true).unwrap();
        assert!(
            done.contains("- \"Register.xlsx\" (sourceId reg)"),
            "{done}"
        );
        assert!(!done.contains("a register of requirements"), "{done}");
    }

    #[test]
    fn templates_are_known_by_folder_or_file_name() {
        for name in [
            "1. Ledning/Mall Beslutsunderlag ver 1.0.docx",
            "Stöd/Riskhantering/Mall för riskhanteringsrapport 1.0.pdf",
            "Utveckla/strategi.dotx",
            "Stöd/Mallar/Intyg.docx",
            "Arkiv/Rutin.pdf",
            "Project_template.docx",
        ] {
            assert!(deferred(name), "{name}");
        }
        for name in [
            "Stöd/Anvisning Granskning.pdf",
            "Mallorca/Rutin.pdf",
            "Stöd/Anvisning Kvalitetsmall.pdf",
            "Stöd/Instruktion mallversioner.pdf",
        ] {
            assert!(!deferred(name), "{name}");
        }
    }

    #[test]
    fn a_source_is_read_only_without_gaps() {
        let start = Progress::default();
        assert_eq!(start.after(8000, None), start, "the last page alone");
        let first = start.after(0, Some(8000));
        assert_eq!((first.upto, first.complete), (8000, false));
        assert_eq!(first.after(16_000, None), first, "a page was skipped");
        assert!(first.after(8000, None).complete);
        assert!(start.after(0, None).complete, "a source of one page");
    }

    #[test]
    fn a_source_that_could_be_read_after_all_is_no_longer_failed() {
        let failed = Progress {
            failed: true,
            ..Progress::default()
        };
        assert!(!failed.after(0, Some(8000)).failed);
    }

    #[test]
    fn an_inventory_needs_whole_flows_or_a_reason_for_none() {
        let none = HashSet::new();
        assert!(parse(&json!({}), &none).is_err());
        assert!(parse(&json!({"noFlows": "a template"}), &none).is_ok());
        let mut one_step = flow("a");
        one_step["steps"] = json!(["Registrera"]);
        assert!(parse(&json!({"flows": [one_step]}), &none).is_err());
        assert!(parse(&json!({"flows": [flow("a"), flow("a")]}), &none).is_err());
        let taken = HashSet::from(["a".to_owned()]);
        assert!(parse(&json!({"flows": [flow("a")]}), &taken).is_err());
    }

    #[test]
    fn the_register_rests_on_the_inventory() {
        let detail = |id: &str, flow: &str| json!({"id": id, "kind": "detail", "flowId": flow, "sourceIds": ["it"]});
        let good = json!({"processes": [
            {"id": "map", "kind": "grouping", "sourceIds": ["it"], "alsoShows": ["inc"]},
            detail("inc", "inc"), detail("supp", "supp")
        ]});
        assert_eq!(register_error(&good, &inventory()), None);

        let one_box =
            json!({"processes": [{"id": "it", "kind": "detail", "sourceIds": ["it", "unread"]}]});
        let said = register_error(&one_box, &inventory()).unwrap();
        for part in [
            "not inventoried",
            "unread",
            "needs flowId",
            "inc (Hantera incident)",
            "supp",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }

        let left_out = json!({"processes": [detail("inc", "inc")], "excludedFlows": [{"flowId": "supp", "reason": "same as inc"}]});
        assert_eq!(register_error(&left_out, &inventory()), None);
    }
}
