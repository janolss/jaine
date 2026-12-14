//! The structure a process register must have: which overview (L0) each process (L1) belongs
//! to, and which band of the main process map it is placed in.

use serde_json::Value;

const BANDS: [&str; 3] = ["core", "management", "support"];
const KINDS: [&str; 3] = ["flow", "grouping", "detail"];

fn text<'a>(process: &'a Value, field: &str) -> Option<&'a str> {
    process
        .get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// What is wrong with the levels, kinds, parents and bands of a register's processes, if
/// anything. The level is depth (L0, L1, L2); the kind says what the model answers: `flow` (a
/// flow map: processes handed over through business objects), `grouping` (a grouped overview:
/// processes without handovers) or `detail` (a detail flow with activities).
pub(crate) fn structure_error(processes: &[Value]) -> Option<String> {
    check(processes, false)
}

/// The register's processes as they hold after the changes of kind and the splits the user has
/// approved, in the order they were decided. The register itself is left as it was approved.
pub(crate) fn with_approved_changes(mut processes: Vec<Value>, history: &[Value]) -> Vec<Value> {
    for decision in history.iter().filter(|d| d["status"] == "approved") {
        let change = &decision["decision"]["kindChange"];
        let mut under = Vec::new();
        for process in processes.iter_mut().filter(|p| p["id"] == change["itemId"]) {
            process["kind"] = change["kind"].clone();
            for child in change["processes"].as_array().into_iter().flatten() {
                under.push(serde_json::json!({"id": child["id"], "name": child["name"], "level": "L2",
                    "kind": "detail", "parent": change["itemId"], "sourceIds": process["sourceIds"]}));
            }
        }
        processes.extend(under);
    }
    processes
}

/// The same check for a register being saved: every entry must say its kind. A register saved
/// before the kinds existed is still read (`structure_error`), with the kind its level implies.
pub(crate) fn new_register_error(processes: &[Value]) -> Option<String> {
    check(processes, true)
}

fn check(processes: &[Value], kind_required: bool) -> Option<String> {
    let id_of = |process: &Value| text(process, "id").unwrap_or("?").to_owned();
    let find = |id: &str| processes.iter().find(|p| text(p, "id") == Some(id));
    let overviews: Vec<&str> = processes
        .iter()
        .filter(|p| text(p, "level") == Some("L0"))
        .filter_map(|p| text(p, "id"))
        .collect();
    if overviews.is_empty() {
        return Some(
            "the register needs at least one overview with level L0 (the main process map)".into(),
        );
    }
    for process in processes {
        let id = id_of(process);
        let default = text(process, "kind").is_none() && !kind_required;
        let Some(kind) = text(process, "kind")
            .or(default.then(|| default_kind(text(process, "level").unwrap_or(""))))
            .filter(|kind| KINDS.contains(kind))
        else {
            return Some(format!(
                "process {id} needs kind flow, grouping or detail (get_methodology overview-kinds): flow = a flow map whose processes hand over business objects, grouping = a grouped overview without handovers, detail = a detail flow with activities"
            ));
        };
        let children = processes
            .iter()
            .any(|p| text(p, "parent") == Some(id.as_str()));
        if kind == "detail" && children {
            return Some(format!(
                "process {id} is a detail flow and has no entries under it; give it kind flow or grouping, or move its children"
            ));
        }
        if kind != "detail" && !children {
            return Some(format!(
                "{} {id} has no process with parent {id}",
                if kind == "flow" {
                    "flow map"
                } else {
                    "grouped overview"
                }
            ));
        }
        match text(process, "level") {
            Some("L0") => {
                if text(process, "parent").is_some() {
                    return Some(format!("process {id} is level L0 and has no parent"));
                }
                if kind == "detail" {
                    return Some(format!(
                        "process {id} is level L0 and must be a flow map or a grouped overview (kind flow or grouping)"
                    ));
                }
            }
            Some("L1") => {
                match text(process, "parent") {
                    Some(parent) if overviews.contains(&parent) => {}
                    _ => {
                        return Some(format!(
                            "process {id} is level L1 and needs parent set to the id of an L0 process in the register"
                        ));
                    }
                }
                if !text(process, "band").is_some_and(|band| BANDS.contains(&band)) {
                    return Some(format!(
                        "process {id} is level L1 and needs band core, management or support (get_methodology main-process-map)"
                    ));
                }
            }
            Some("L2") => {
                let parent = text(process, "parent").and_then(find);
                if !parent.is_some_and(|p| {
                    text(p, "level") == Some("L1") && text(p, "kind").is_some_and(|k| k != "detail")
                }) {
                    return Some(format!(
                        "process {id} is level L2 and needs parent set to the id of an L1 flow map or grouped overview in the register"
                    ));
                }
            }
            _ => return Some(format!("process {id} needs level L0, L1 or L2")),
        }
    }
    None
}

/// The kind a register entry has when it does not say: an overview is a flow map, the rest
/// are detail flows. Runs started before the kinds existed keep working.
pub(crate) fn default_kind(level: &str) -> &'static str {
    if level == "L0" { "flow" } else { "detail" }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn map() -> Value {
        json!({"id": "map", "level": "L0", "kind": "flow"})
    }

    #[test]
    fn a_register_with_an_overview_and_placed_processes_is_accepted() {
        let register = [
            map(),
            json!({"id": "sales", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
            json!({"id": "it", "level": "L1", "kind": "detail", "parent": "map", "band": "support"}),
        ];
        assert_eq!(structure_error(&register), None);
    }

    #[test]
    fn a_mixed_hierarchy_with_a_grouped_overview_and_a_level_below_it_is_accepted() {
        let register = [
            map(),
            json!({"id": "sales", "level": "L1", "kind": "detail", "parent": "map", "band": "core"}),
            json!({"id": "delivery", "level": "L1", "kind": "grouping", "parent": "map", "band": "core"}),
            json!({"id": "stock", "level": "L2", "kind": "detail", "parent": "delivery"}),
            json!({"id": "transport", "level": "L2", "kind": "detail", "parent": "delivery"}),
        ];
        assert_eq!(structure_error(&register), None);
    }

    #[test]
    fn each_gap_is_named() {
        let l0 = map();
        let only_overview = [l0.clone()];
        assert!(
            structure_error(&only_overview)
                .unwrap()
                .contains("flow map map has no process")
        );
        assert!(
            structure_error(&[
                json!({"id": "a", "level": "L1", "kind": "detail", "parent": "map", "band": "core"})
            ])
            .unwrap()
            .contains("at least one overview")
        );
        let no_level = [
            l0.clone(),
            json!({"id": "a", "kind": "detail", "parent": "map", "band": "core"}),
        ];
        assert!(
            structure_error(&no_level)
                .unwrap()
                .contains("process a needs level")
        );
        let no_parent = [
            l0.clone(),
            json!({"id": "a", "level": "L1", "kind": "detail", "band": "core"}),
        ];
        assert!(structure_error(&no_parent).unwrap().contains("parent"));
        let unknown_parent = [
            l0.clone(),
            json!({"id": "a", "level": "L1", "kind": "detail", "parent": "zzz", "band": "core"}),
        ];
        assert!(structure_error(&unknown_parent).unwrap().contains("parent"));
        let no_band = [
            l0.clone(),
            json!({"id": "a", "level": "L1", "kind": "detail", "parent": "map"}),
        ];
        assert!(structure_error(&no_band).unwrap().contains("band"));
        let bad_band = [
            l0,
            json!({"id": "a", "level": "L1", "kind": "detail", "parent": "map", "band": "kärna"}),
        ];
        assert!(structure_error(&bad_band).unwrap().contains("band"));
    }

    #[test]
    fn the_kind_is_required_and_has_to_fit_the_place_in_the_hierarchy() {
        let l1 =
            json!({"id": "a", "level": "L1", "kind": "detail", "parent": "map", "band": "core"});
        let no_kind = [
            map(),
            json!({"id": "a", "level": "L1", "parent": "map", "band": "core"}),
        ];
        assert!(new_register_error(&no_kind).unwrap().contains("needs kind"));
        assert_eq!(
            structure_error(&no_kind),
            None,
            "a register saved before the kinds existed is still read"
        );
        let unknown = [
            map(),
            json!({"id": "a", "level": "L1", "kind": "chart", "parent": "map", "band": "core"}),
        ];
        assert!(structure_error(&unknown).unwrap().contains("needs kind"));
        let detail_overview = [
            json!({"id": "map", "level": "L0", "kind": "detail"}),
            l1.clone(),
        ];
        assert!(
            structure_error(&detail_overview)
                .unwrap()
                .contains("is a detail flow and has no entries under it")
        );
        let empty_group = [
            map(),
            json!({"id": "g", "level": "L1", "kind": "grouping", "parent": "map", "band": "support"}),
        ];
        assert!(
            structure_error(&empty_group)
                .unwrap()
                .contains("grouped overview g has no process")
        );
        let detail_with_child = [
            map(),
            l1.clone(),
            json!({"id": "b", "level": "L2", "kind": "detail", "parent": "a"}),
        ];
        assert!(
            structure_error(&detail_with_child)
                .unwrap()
                .contains("a detail flow and has no entries under it")
        );
        let l2_under_l0 = [
            map(),
            l1,
            json!({"id": "b", "level": "L2", "kind": "detail", "parent": "map"}),
        ];
        assert!(
            structure_error(&l2_under_l0)
                .unwrap()
                .contains("L2 and needs parent")
        );
    }

    #[test]
    fn old_entries_without_a_kind_get_one_from_their_level() {
        assert_eq!(default_kind("L0"), "flow");
        assert_eq!(default_kind("L1"), "detail");
    }
}

#[cfg(test)]
mod change_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_approved_split_is_part_of_the_register_that_is_delivered() {
        let register = vec![
            json!({"id": "map", "level": "L0", "kind": "grouping", "sourceIds": ["s"]}),
            json!({"id": "it", "level": "L1", "kind": "detail", "parent": "map", "band": "support", "sourceIds": ["s"]}),
        ];
        let decided = |status: &str| {
            vec![
                json!({"status": status, "decision": {"kindChange": {"itemId": "it", "kind": "grouping",
                "processes": [{"id": "a", "name": "A"}, {"id": "b", "name": "B"}]}}}),
            ]
        };
        assert_eq!(
            with_approved_changes(register.clone(), &decided("rejected")),
            register
        );
        let held = with_approved_changes(register, &decided("approved"));
        assert_eq!(held.len(), 4);
        assert_eq!(structure_error(&held), None);
    }
}
