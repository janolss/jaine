//! The catalog of roles, systems and business objects, collected from the processes G1 designed.
//!
//! One entry per name (compared without case), with the processes that use it, so the later phases
//! reuse a symbol instead of making a second one. The names are as the designs wrote them, in the
//! primary language, one name per symbol.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Default)]
struct Kinds {
    roles: BTreeMap<String, (String, Vec<String>)>,
    systems: BTreeMap<String, (String, Vec<String>)>,
    documents: BTreeMap<String, (String, Vec<String>)>,
    objects: BTreeMap<String, (String, Vec<String>)>,
}

fn add(map: &mut BTreeMap<String, (String, Vec<String>)>, name: &str, process: &str) {
    let name = name.trim().trim_matches('`').trim();
    if name.is_empty() {
        return;
    }
    let entry = map.entry(name.to_lowercase()).or_insert_with(|| (name.to_owned(), Vec::new()));
    if !entry.1.iter().any(|p| p == process) {
        entry.1.push(process.to_owned());
    }
}

fn read_text(kinds: &mut Kinds, process: &str, text: &str) {
    for line in text.lines() {
        let line = line.trim();
        let lower = line.to_lowercase();
        // `Ja:`/`Nej:` prefix a branch line; the content after it is what counts.
        let body = ["ja:", "nej:"]
            .iter()
            .find_map(|p| lower.strip_prefix(p).map(|_| line[line.len() - lower.strip_prefix(p).unwrap().len()..].trim()))
            .unwrap_or(line);
        let body_lower = body.to_lowercase();
        if let Some(rest) = body_lower.strip_prefix("input:").or_else(|| body_lower.strip_prefix("output:")) {
            add(&mut kinds.objects, &body[body.len() - rest.len()..], process);
        } else if body_lower.starts_with("aktivitet:") {
            for part in body.split(" — ").skip(1) {
                let part_lower = part.trim().to_lowercase();
                for key in ["ansvarig:", "används:", "styrdokument:"] {
                    if let Some(rest) = part_lower.strip_prefix(key) {
                        let names = &part.trim()[part.trim().len() - rest.len()..];
                        for name in names.split(',') {
                            let target = match key {
                                "ansvarig:" => &mut kinds.roles,
                                "används:" => &mut kinds.systems,
                                _ => &mut kinds.documents,
                            };
                            add(target, name, process);
                        }
                    }
                }
            }
        }
    }
}

fn entries(map: BTreeMap<String, (String, Vec<String>)>) -> Vec<Value> {
    map.into_values().map(|(name, used_in)| json!({"name": name, "usedIn": used_in})).collect()
}

/// The catalog of every process designed in the cards (`card.design.processes`).
pub(crate) fn from_cards(cards: &Map<String, Value>) -> Value {
    let mut kinds = Kinds::default();
    for card in cards.values() {
        for process in card["design"]["processes"].as_array().into_iter().flatten() {
            read_text(&mut kinds, process["title"].as_str().unwrap_or_default(), process["text"].as_str().unwrap_or_default());
        }
    }
    json!({"roles": entries(kinds.roles), "systems": entries(kinds.systems), "documents": entries(kinds.documents), "businessObjects": entries(kinds.objects)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_collected_once_with_the_processes_that_use_them() {
        let text = "Input: Order\nAktivitet: Registrera order — ansvarig: Säljare, Kundtjänst — används: CRM\nOutput: Orderunderlag\n\
                    Vägval: Godkänd?\nJa: Aktivitet: Skicka — ansvarig: säljare\nOutput: Orderbekräftelse\nNej: Output: Avslag";
        let other = "Aktivitet: Följa upp — ansvarig: Säljare — används: crm\nOutput: Orderbekräftelse";
        let mut cards = Map::new();
        cards.insert("a".into(), json!({"design": {"processes": [{"title": "Ta order", "text": text}]}}));
        cards.insert("b".into(), json!({"design": {"processes": [{"title": "Följa upp", "text": other}]}}));
        cards.insert("c".into(), json!({"status": "error"}));
        let catalog = from_cards(&cards);
        let names = |kind: &str| -> Vec<String> {
            catalog[kind].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_owned()).collect()
        };
        assert_eq!(names("roles"), ["Kundtjänst", "Säljare"]);
        assert_eq!(names("systems"), ["CRM"]);
        assert_eq!(names("businessObjects"), ["Avslag", "Order", "Orderbekräftelse", "Orderunderlag"]);
        assert_eq!(catalog["roles"][1]["usedIn"], json!(["Ta order", "Följa upp"]));
        assert_eq!(catalog["businessObjects"][2]["usedIn"], json!(["Ta order", "Följa upp"]));
    }
}
