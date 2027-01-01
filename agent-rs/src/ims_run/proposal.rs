//! IMS v1 only. Legacy artifacts stay on their original reader.
//! Source ranges count Unicode scalar values, start inclusive and end exclusive.
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

static SCHEMA: LazyLock<jsonschema::Validator> = LazyLock::new(|| {
    let schema = serde_json::from_str(include_str!(
        "../../tests/fixtures/ims_run/ims-v1.schema.json"
    ))
    .unwrap();
    jsonschema::validator_for(&schema).unwrap()
});

pub(super) fn list<'a>(p: &'a Value, k: &str) -> &'a [Value] {
    p[k].as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(super) fn field<'a>(p: &'a Value, k: &str) -> &'a str {
    p[k].as_str().unwrap_or_default()
}

fn allowed(kind: &str, a: &str, b: &str) -> bool {
    match kind {
        "FLOW" => matches!(
            (a, b),
            ("activity", "businessObject")
                | ("businessObject", "activity" | "or" | "and")
                | ("or" | "and", "activity")
        ),
        "CONTROLS" => matches!(a, "requirement" | "core_document") && b == "activity",
        "IS_USED_BY" => matches!(a, "application" | "core_document") && b == "activity",
        "RACI_RESPONSIBLE" => a == "role" && b == "activity",
        _ => false,
    }
}
pub(super) fn validate(p: &Value) -> Result<(), &'static str> {
    if p["schemaVersion"] != 1 {
        return Err("unknown-version");
    }
    if let Err(e) = SCHEMA.validate(p) {
        let path = e.instance_path().to_string();
        return Err(if path.ends_with("/type") {
            if path.starts_with("/relations/") {
                "wrong-relation"
            } else {
                "unknown-type"
            }
        } else {
            "invalid-schema"
        });
    }
    let mut ids = HashSet::from([field(p, "processId")]);
    let mut nodes = HashMap::new();
    for group in [
        "activities",
        "objects",
        "gateways",
        "sources",
        "relations",
        "openQuestions",
    ] {
        for n in list(p, group) {
            let id = field(n, "id");
            if !ids.insert(id) {
                return Err("duplicate-id");
            }
            if matches!(group, "activities" | "objects" | "gateways") {
                nodes.insert(
                    id,
                    if group == "activities" {
                        "activity"
                    } else {
                        field(n, "type")
                    },
                );
            }
        }
    }
    let mut sources = HashSet::new();
    for s in list(p, "sources") {
        sources.insert(field(s, "id"));
        let start = s["startChar"].as_u64().ok_or("invalid-range")?;
        if s["endChar"].as_u64() != Some(start + field(s, "quote").chars().count() as u64) {
            return Err("invalid-range");
        }
    }
    for k in ["activities", "objects", "gateways", "relations"] {
        for item in list(p, k) {
            if list(item, "evidence")
                .iter()
                .any(|e| !sources.contains(e.as_str().unwrap_or_default()))
            {
                return Err("unknown-reference");
            }
        }
    }
    for q in list(p, "openQuestions") {
        if !ids.contains(field(q, "target")) {
            return Err("unknown-reference");
        }
    }
    for r in list(p, "relations") {
        let a = nodes.get(field(r, "from")).ok_or("unknown-reference")?;
        let b = nodes.get(field(r, "to")).ok_or("unknown-reference")?;
        let kind = field(r, "type");
        if !allowed(kind, a, b) {
            return Err(if allowed(kind, b, a) {
                "reversed"
            } else {
                "wrong-relation"
            });
        }
    }
    let incoming = |id: &str| {
        list(p, "relations")
            .iter()
            .filter(|r| r["type"] == "FLOW" && field(r, "to") == id)
            .count()
    };
    for a in list(p, "activities") {
        if a.get("inputMode").is_some() && incoming(field(a, "id")) < 2 {
            return Err("wrong-input-mode");
        }
    }
    for o in list(p, "objects") {
        let made = incoming(field(o, "id")) > 0;
        let bo = o["type"] == "businessObject";
        if (o.get("origin").is_some() && (!bo || made))
            || (o.get("recipient").is_some() && !(bo && made))
        {
            return Err("wrong-external");
        }
    }
    Ok(())
}

pub(super) struct Correction<'a> {
    pub revision: u64,
    pub target: &'a str,
    pub field: &'a str,
    pub replacement: Value,
}
pub(super) fn correct(p: &Value, c: Correction<'_>) -> Result<Value, &'static str> {
    validate(p)?;
    if p["revision"] != c.revision {
        return Err("stale-revision");
    }
    if !matches!(
        c.field,
        "title"
            | "titles"
            | "statement"
            | "description"
            | "interpretation"
            | "condition"
            | "evidence"
            | "scope"
            | "openQuestions"
            | "inputMode"
            | "origin"
            | "recipient"
    ) {
        return Err("immutable-field");
    }
    let mut next = p.clone();
    let target = if field(p, "processId") == c.target {
        &mut next
    } else {
        let (group, i) = ["activities", "objects", "gateways", "relations"]
            .into_iter()
            .find_map(|k| {
                list(p, k)
                    .iter()
                    .position(|v| field(v, "id") == c.target)
                    .map(|i| (k, i))
            })
            .ok_or("unknown-reference")?;
        &mut next[group][i]
    };
    if target[c.field] != c.replacement {
        let translations = match c.field {
            "title" => Some("titles"),
            "description" => Some("descriptions"),
            "condition" => Some("conditions"),
            _ => None,
        };
        if let Some(key) = translations {
            target.as_object_mut().ok_or("invalid-schema")?.remove(key);
        }
    }
    target[c.field] = c.replacement;
    next["revision"] = (c.revision + 1).into();
    validate(&next)?;
    Ok(next)
}

#[cfg(test)]
pub(super) fn cases() -> Value {
    serde_json::from_str(include_str!(
        "../../tests/fixtures/ims_run/ims-v1.cases.json"
    ))
    .unwrap()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shared_contract() {
        let fixture = cases();
        for (good, broken) in [("valid", "invalid"), ("validExtended", "invalidExtended")] {
            let p = &fixture[good];
            validate(p).unwrap();
            for bad in list(&fixture, broken) {
                let mut copy = p.clone();
                *copy
                    .pointer_mut(&format!("/{}", bad[0].as_str().unwrap()))
                    .unwrap() = bad[1].clone();
                assert_eq!(
                    validate(&copy).unwrap_err(),
                    bad[2].as_str().unwrap(),
                    "{bad}"
                );
            }
        }
    }
    #[test]
    fn rename_by_id() {
        let mut p = cases()["valid"].clone();
        p["activities"][0]["titles"] = serde_json::json!({"en_GB": "Old wording"});
        let change = || Correction {
            revision: 1,
            target: "a1",
            field: "title",
            replacement: "Nytt namn".into(),
        };
        let next = correct(&p, change()).unwrap();
        let copy: Value = serde_json::from_str(&next.to_string()).unwrap();
        validate(&copy).unwrap();
        assert_eq!(copy["relations"], p["relations"]);
        assert_eq!(copy["activities"][1], p["activities"][1]);
        assert_eq!(copy["activities"][0]["title"], "Nytt namn");
        assert!(copy["activities"][0]["titles"].is_null());
        assert_eq!(copy["relations"][4]["to"], "a1");
        assert_eq!(correct(&copy, change()).unwrap_err(), "stale-revision");
    }
}
