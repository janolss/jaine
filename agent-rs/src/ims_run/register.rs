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

/// The register read in the sources is a draft: what the build shows is laid over it. The
/// approved artifact stays as it was, so that no approval goes stale. A change that no longer
/// fits is passed over.
pub(crate) fn with_adjustments(register: &mut Value, adjustments: &[Value]) {
    for change in adjustments
        .iter()
        .flat_map(|adjustment| adjustment["changes"].as_array().into_iter().flatten())
    {
        let _ = apply_changes(register, std::slice::from_ref(change));
    }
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

/// Corrects a register entry by entry, so that nobody has to write it all out again: the fields
/// given replace those of the entry with that id, `null` takes a field away, `remove` takes
/// the entry away and a new id adds one. A change without id sets a field of the register.
pub(crate) fn apply_changes(register: &mut Value, changes: &[Value]) -> Result<(), String> {
    let whole = register
        .as_object_mut()
        .ok_or("the register is not a JSON object")?;
    for change in changes {
        let fields = change
            .as_object()
            .ok_or_else(|| format!("each change is an object: {change}"))?;
        let Some(id) = text(change, "id") else {
            for (key, value) in fields {
                if key == "processes" {
                    return Err("change the processes one by one, each with its id".into());
                }
                whole.insert(key.clone(), value.clone());
            }
            continue;
        };
        let processes = whole
            .entry("processes")
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()
            .ok_or("the register has no processes list")?;
        let at = processes.iter().position(|p| text(p, "id") == Some(id));
        if fields.get("remove") == Some(&Value::Bool(true)) {
            let at = at.ok_or_else(|| format!("no entry has the id {id}"))?;
            processes.remove(at);
            continue;
        }
        let Some(at) = at else {
            if text(change, "name").is_none() {
                return Err(format!(
                    "no entry has the id {id}; a new entry needs all its fields"
                ));
            }
            processes.push(change.clone());
            continue;
        };
        let entry = processes[at]
            .as_object_mut()
            .ok_or("a register entry is not an object")?;
        for (key, value) in fields {
            if value.is_null() {
                entry.remove(key);
            } else {
                entry.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(())
}

/// The same check for a register being saved: every entry must say its kind. A register saved
/// before the kinds existed is still read (`structure_error`), with the kind its level implies.
pub(crate) fn new_register_error(processes: &[Value]) -> Option<String> {
    check(processes, true)
        .or_else(|| support_area_error(processes))
        .or_else(|| core_flow_error(processes))
}

/// The business objects an entry names: the core flow of the main process map, or what a
/// detail flow takes in and gives out.
pub(crate) fn business_objects(entry: &Value) -> Vec<&str> {
    let ends = ["input", "output"]
        .into_iter()
        .filter_map(|key| text(entry, key).map(str::trim))
        .filter(|object| !object.is_empty());
    let handed = entry
        .get("handovers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|handover| text(handover, "object"));
    core_objects(entry)
        .into_iter()
        .chain(ends)
        .chain(handed)
        .collect()
}

/// The business objects of a core flow on the main process map: what starts it, what each core
/// process hands to the next and what comes out of the last one.
pub(crate) fn core_objects(entry: &Value) -> Vec<&str> {
    entry
        .get("objects")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|object| !object.is_empty())
        .collect()
}

/// A main process map that is a flow names its business objects, one more than it has core
/// processes.
fn core_flow_error(processes: &[Value]) -> Option<String> {
    let start = processes
        .iter()
        .find(|p| text(p, "level") == Some("L0") && text(p, "kind") == Some("flow"))?;
    let id = text(start, "id")?;
    let core = processes
        .iter()
        .filter(|p| text(p, "parent") == Some(id) && text(p, "band") == Some("core"))
        .count();
    let objects = core_objects(start).len();
    (core == 0 || objects != core + 1).then(|| {
        format!(
            "process {id} is the main process map as a flow: give it \"objects\", the business objects of the core flow in order ({} for {core} core processes: what starts the flow, what each core process hands to the next, and what comes out of the last), with the core processes listed in flow order. It has {objects}. When the sources give no clear business objects, do not invent them: give it kind grouping instead, with the core processes still listed in flow order.",
            core + 1
        )
    })
}

/// The most processes one support area may hold.
const SUPPORT_AREA: usize = 15;

/// The support processes are grouped into areas, each with a box of its own in the third band
/// of the main process map. One area that takes them all in says nothing to its reader.
fn support_area_error(processes: &[Value]) -> Option<String> {
    processes
        .iter()
        .filter(|p| text(p, "level") == Some("L1") && text(p, "band") == Some("support"))
        .find_map(|area| {
            let id = text(area, "id")?;
            let held = processes
                .iter()
                .filter(|p| text(p, "parent") == Some(id))
                .count();
            (held > SUPPORT_AREA).then(|| {
                format!(
                    "support area {id} holds {held} processes, at most {SUPPORT_AREA}. Do not gather the support processes under one overview: make each support area (what it supports, for example purchasing or work environment) its own L1 grouping with parent L0 and band support, and give its processes that parent. A support process that belongs to no area is itself L1 with band support and kind detail."
                )
            })
        })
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

    #[test]
    fn support_processes_are_not_gathered_under_one_area() {
        use serde_json::json;
        let register = |band: &str, held: usize| {
            let mut processes = vec![
                json!({"id":"top","level":"L0","kind":"grouping"}),
                json!({"id":"area","level":"L1","kind":"grouping","parent":"top","band":band}),
                json!({"id":"alone","level":"L1","kind":"detail","parent":"top","band":"support"}),
            ];
            processes.extend((0..held).map(
                |n| json!({"id":format!("p{n}"),"level":"L2","kind":"detail","parent":"area"}),
            ));
            processes
        };
        assert_eq!(super::new_register_error(&register("support", 15)), None);
        assert!(
            super::new_register_error(&register("support", 16))
                .is_some_and(|why| why.contains("support area area holds 16"))
        );
        assert_eq!(super::new_register_error(&register("core", 16)), None);
        // A register saved before is still read.
        assert_eq!(super::structure_error(&register("support", 16)), None);
    }

    #[test]
    fn a_core_flow_names_what_is_handed_over() {
        use serde_json::json;
        let register = |kind: &str, objects: serde_json::Value| {
            vec![
                json!({"id":"top","level":"L0","kind":kind,"objects":objects}),
                json!({"id":"a","level":"L1","kind":"detail","parent":"top","band":"core"}),
                json!({"id":"b","level":"L1","kind":"detail","parent":"top","band":"core"}),
                json!({"id":"c","level":"L1","kind":"detail","parent":"top","band":"support"}),
            ]
        };
        let three = json!(["Behov", "Lösning", "Tjänst"]);
        assert_eq!(super::new_register_error(&register("flow", three)), None);
        assert!(
            super::new_register_error(&register("flow", json!(["Behov"])))
                .is_some_and(|why| why.contains("3 for 2 core processes"))
        );
        assert_eq!(
            super::new_register_error(&register("grouping", json!(null))),
            None
        );
    }

    #[test]
    fn a_register_is_corrected_entry_by_entry() {
        use serde_json::json;
        let mut register = json!({"language":"sv_SE","processes":[
            {"id":"a","name":"Fel namn","kind":"flow","flowId":"x"},
            {"id":"b","name":"Behålls"}]});
        super::apply_changes(
            &mut register,
            &[
                json!({"id":"a","name":"Köpa in varor","flowId":null}),
                json!({"id":"c","name":"Ny post"}),
                json!({"id":"b","remove":true}),
                json!({"excludedFlows":[]}),
            ],
        )
        .unwrap();
        assert_eq!(
            register,
            json!({"language":"sv_SE","excludedFlows":[],"processes":[
                {"id":"a","name":"Köpa in varor","kind":"flow"},
                {"id":"c","name":"Ny post"}]})
        );
        assert!(super::apply_changes(&mut register, &[json!({"id":"z","kind":"detail"})]).is_err());
    }
}
