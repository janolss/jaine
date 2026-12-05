//! A G1 card rendered from what modelM8 answers to `propose_model_from_text`, so the card shows what
//! modelM8 understood and not a second reading of the document. Nothing is classified here: the
//! kind of every item (application, template, governing document) is the one modelM8 reports in
//! `usedByTypes` and `controlledBy`; this only lays it out per step.

use serde_json::Value;

fn text_list(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

/// `name (relation: a; b)` pieces of one step, in the words of modelM8's relations.
fn relations(detail: &Value) -> Vec<String> {
    let types = &detail["usedByTypes"];
    let (mut systems, mut templates) = (Vec::new(), Vec::new());
    for name in text_list(&detail["usedBy"]) {
        match types[name.as_str()].as_str().map(str::to_lowercase).as_deref() {
            Some("core_document" | "coredocument") => templates.push(name),
            _ => systems.push(name),
        }
    }
    let governing = text_list(&detail["controlledBy"]);
    let mut out = Vec::new();
    for (label, names) in [("system", systems), ("mall", templates), ("styrdokument", governing)] {
        if !names.is_empty() {
            out.push(format!("{label}: {}", names.join(", ")));
        }
    }
    out
}

/// The card of one designed process. `proposal` is the answer as modelM8 returned it.
pub(crate) fn card(purpose: &str, source: &str, proposal: &Value) -> String {
    let body = if proposal["data"].is_object() { &proposal["data"] } else { proposal };
    let chain = body["chain"].as_array().cloned().unwrap_or_default();
    let details = body["activities"].as_array().cloned().unwrap_or_default();
    let mut out = String::new();
    if !purpose.is_empty() {
        out.push_str(&format!("Syfte: {purpose}\n"));
    }
    if !source.is_empty() {
        out.push_str(&format!("Källa: {source}\n"));
    }
    out.push_str("Steg:\n");
    let mut roles: Vec<String> = Vec::new();
    let steps = chain.iter().filter(|node| node["kind"] == "activity");
    for (index, node) in steps.enumerate() {
        let title = node["title"].as_str().unwrap_or("?");
        let detail = details.iter().find(|d| d["title"].as_str() == Some(title)).unwrap_or(&Value::Null);
        let performers = text_list(&detail["performers"]);
        for role in &performers {
            if !roles.contains(role) {
                roles.push(role.clone());
            }
        }
        let mut line = format!("{}. {title}", index + 1);
        if !performers.is_empty() {
            line.push_str(&format!(" — {}", performers.join(", ")));
        }
        let related = relations(detail);
        if !related.is_empty() {
            line.push_str(&format!(" ({})", related.join("; ")));
        }
        out.push_str(&line);
        out.push('\n');
    }
    if !roles.is_empty() {
        out.push_str(&format!("Roller: {}\n", roles.join("; ")));
    }
    let objects: Vec<&str> = chain.iter().filter(|n| n["kind"] == "businessObject").filter_map(|n| n["title"].as_str()).collect();
    if let (Some(first), Some(last)) = (objects.first(), objects.last()) {
        out.push_str(&format!("Verksamhetsobjekt in: {first}\nVerksamhetsobjekt ut: {last}\n"));
    }
    let choices: Vec<&str> = chain.iter().filter(|n| matches!(n["kind"].as_str(), Some("or" | "and"))).filter_map(|n| n["title"].as_str()).collect();
    if !choices.is_empty() {
        out.push_str(&format!("Vägval: {}\n", choices.join("; ")));
    }
    out.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_step_shows_its_system_template_and_governing_document_as_modelm8_typed_them() {
        let proposal = json!({"data": {
            "chain": [
                {"kind": "businessObject", "title": "Kundämne"},
                {"kind": "activity", "title": "Kvalificera kund"},
                {"kind": "businessObject", "title": "Kvalificerad affärsmöjlighet"},
                {"kind": "activity", "title": "Ta fram offert"},
                {"kind": "businessObject", "title": "Offert"}],
            "activities": [
                {"title": "Kvalificera kund", "performers": ["Account Manager"], "controlledBy": ["Attesträtt"],
                 "usedBy": ["Cinode CRM", "Kvalificeringsmall"], "usedByTypes": {"Kvalificeringsmall": "core_document"}},
                {"title": "Ta fram offert", "performers": ["Account Manager", "Säljchef"], "controlledBy": [], "usedBy": []}]}});
        let text = card("Sälja uppdrag.", "Sales.docx — Försäljning", &proposal);
        assert!(text.contains("1. Kvalificera kund — Account Manager (system: Cinode CRM; mall: Kvalificeringsmall; styrdokument: Attesträtt)"));
        assert!(text.contains("2. Ta fram offert — Account Manager, Säljchef\n"));
        assert!(text.contains("Roller: Account Manager; Säljchef"));
        assert!(text.contains("Verksamhetsobjekt in: Kundämne\nVerksamhetsobjekt ut: Offert"));
        assert!(!text.contains("Vägval"));
    }

    #[test]
    fn an_empty_answer_gives_a_card_without_steps() {
        assert_eq!(card("", "", &json!({})), "Steg:");
    }
}
