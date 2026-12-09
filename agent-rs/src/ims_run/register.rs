//! The structure a process register must have: which overview (L0) each process (L1) belongs
//! to, and which band of the main process map it is placed in.

use serde_json::Value;

const BANDS: [&str; 3] = ["core", "management", "support"];

fn text<'a>(process: &'a Value, field: &str) -> Option<&'a str> {
    process.get(field).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// What is wrong with the levels, parents and bands of a register's processes, if anything.
pub(crate) fn structure_error(processes: &[Value]) -> Option<String> {
    let id_of = |process: &Value| text(process, "id").unwrap_or("?").to_owned();
    let overviews: Vec<&str> = processes.iter().filter(|p| text(p, "level") == Some("L0")).filter_map(|p| text(p, "id")).collect();
    if overviews.is_empty() {
        return Some("the register needs at least one overview with level L0 (the main process map)".into());
    }
    for process in processes {
        let id = id_of(process);
        match text(process, "level") {
            Some("L0") => {
                if text(process, "parent").is_some() {
                    return Some(format!("process {id} is level L0 and has no parent"));
                }
                if !processes.iter().any(|p| text(p, "parent") == Some(id.as_str())) {
                    return Some(format!("overview {id} has no process with parent {id}"));
                }
            }
            Some("L1") => {
                match text(process, "parent") {
                    Some(parent) if overviews.contains(&parent) => {}
                    _ => return Some(format!("process {id} is level L1 and needs parent set to the id of an L0 process in the register")),
                }
                if !text(process, "band").is_some_and(|band| BANDS.contains(&band)) {
                    return Some(format!("process {id} is level L1 and needs band core, management or support (get_methodology main-process-map)"));
                }
            }
            _ => return Some(format!("process {id} needs level L0 or L1")),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_register_with_an_overview_and_placed_processes_is_accepted() {
        let register = [
            json!({"id": "map", "level": "L0"}),
            json!({"id": "sales", "level": "L1", "parent": "map", "band": "core"}),
            json!({"id": "it", "level": "L1", "parent": "map", "band": "support"}),
        ];
        assert_eq!(structure_error(&register), None);
    }

    #[test]
    fn each_gap_is_named() {
        let l0 = json!({"id": "map", "level": "L0"});
        let only_overview = [l0.clone()];
        assert!(structure_error(&only_overview).unwrap().contains("overview map has no process"));
        assert!(structure_error(&[json!({"id": "a", "level": "L1", "parent": "map", "band": "core"})]).unwrap().contains("at least one overview"));
        let no_level = [l0.clone(), json!({"id": "a", "parent": "map", "band": "core"})];
        assert!(structure_error(&no_level).unwrap().contains("process a needs level"));
        let no_parent = [l0.clone(), json!({"id": "a", "level": "L1", "band": "core"})];
        assert!(structure_error(&no_parent).unwrap().contains("parent"));
        let unknown_parent = [l0.clone(), json!({"id": "a", "level": "L1", "parent": "zzz", "band": "core"})];
        assert!(structure_error(&unknown_parent).unwrap().contains("parent"));
        let no_band = [l0.clone(), json!({"id": "a", "level": "L1", "parent": "map"})];
        assert!(structure_error(&no_band).unwrap().contains("band"));
        let bad_band = [l0, json!({"id": "a", "level": "L1", "parent": "map", "band": "kärna"})];
        assert!(structure_error(&bad_band).unwrap().contains("band"));
    }
}
