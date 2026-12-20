//! Lossless presentation of repeated fields in successful read results.
//! Never used as input to evidence checks, write arguments or the tool gate.
use serde_json::{Map, Value};

fn nonempty(v: &Value) -> bool {
    v.as_str().is_some_and(|s| !s.trim().is_empty())
}

/// Keep every check in order and leave all failed checks inline. A proposal is
/// applied by proposalId, never by passing this presentation as a proposal.
pub(super) fn proposal(result: &Value) -> Option<String> {
    let object = result.as_object()?;
    if !nonempty(&result["proposalId"])
        || !nonempty(&result["modelType"])
        || !nonempty(&result["title"])
        || !result["steps"].is_array()
        || !object.keys().all(|k| {
            matches!(
                k.as_str(),
                "proposalId"
                    | "modelType"
                    | "title"
                    | "processTitle"
                    | "chain"
                    | "activities"
                    | "branches"
                    | "steps"
                    | "methodologyNotes"
                    | "namingChecks"
                    | "advisories"
                    | "nextSuggestedTools"
            )
        })
    {
        return None;
    }
    let checks = result["namingChecks"].as_array()?;
    let mut hints = Map::new();
    let mut repeated = false;
    for check in checks {
        if !nonempty(&check["title"]) || !nonempty(&check["objectType"]) {
            return None;
        }
        if !check["pass"].as_bool()? {
            continue;
        }
        let kind = check["objectType"].as_str()?;
        let hint = &check["hint"];
        if !nonempty(hint) || check.as_object()?.len() != 4 {
            return None;
        }
        if let Some(previous) = hints.get(kind) {
            if previous != hint {
                return None;
            }
            repeated = true;
        } else {
            hints.insert(kind.to_owned(), hint.clone());
        }
    }
    if !repeated {
        return None;
    }
    let mut view = result.clone();
    for check in view["namingChecks"].as_array_mut()? {
        if check["pass"] == true {
            check.as_object_mut()?.remove("hint");
        }
    }
    view["passedNamingHintsByObjectType"] = Value::Object(hints);
    let text = view.to_string();
    (text.len() < result.to_string().len()).then_some(text)
}

/// Only factor fields shared by *all* informational findings. Each message,
/// title and vertex reference stays with its original finding.
pub(super) fn review(view: &mut Value, target: &str) -> Option<()> {
    let rows = view["findings"].as_array()?;
    let summary = &view["summary"];
    if rows.len() < 2
        || target.is_empty()
        || view["modelId"] != target
        || view["ok"] != true
        || summary["ok"] != true
        || summary["warningCount"] != 0
        || summary["errorCount"] != 0
        || summary["infoCount"].as_u64()? != rows.len() as u64
        || view["translations"]["passed"] != true
        || !view["translations"]["untranslated"].as_array()?.is_empty()
        || !view["correctionTools"].as_array()?.is_empty()
        || !view.as_object()?.keys().all(|k| {
            matches!(
                k.as_str(),
                "modelId"
                    | "modelTitle"
                    | "modelKind"
                    | "overviewKind"
                    | "ok"
                    | "summary"
                    | "findings"
                    | "correctionTools"
                    | "translations"
                    | "summaryText"
            )
        })
    {
        return None;
    }
    let fields = ["id", "category", "severity", "suggestion", "fixWith"];
    let first = &rows[0];
    if first["severity"] != "info"
        || !first["fixWith"].as_array()?.is_empty()
        || !nonempty(&first["id"])
        || !nonempty(&first["category"])
        || !nonempty(&first["suggestion"])
        || !rows.iter().all(|row| {
            row.as_object().is_some_and(|obj| obj.len() == 8)
                && nonempty(&row["message"])
                && row["titles"].is_array()
                && row["vertexIds"].is_array()
                && fields.iter().all(|key| row[*key] == first[*key])
        })
    {
        return None;
    }
    let shared: Map<_, _> = fields
        .iter()
        .map(|k| (k.to_string(), first[*k].clone()))
        .collect();
    for row in view["findings"].as_array_mut()? {
        for field in fields {
            row.as_object_mut()?.remove(field);
        }
    }
    view["sharedFieldsForAllFindings"] = Value::Object(shared);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn proposal_result() -> Value {
        let hint = "Use an action and an object for every activity in this process.";
        json!({"proposalId":"p", "title":"Flöde", "modelType":"process", "steps":[{"title":"A"}],
            "namingChecks":[
                {"title":"A","objectType":"Activity","pass":true,"hint":hint},
                {"title":"B","objectType":"Activity","pass":false,"hint":"Fix B","rule":"verb"},
                {"title":"C","objectType":"Activity","pass":true,"hint":hint}
            ], "advisories":[{"severity":"warning","hint":"Keep this"}]})
    }

    fn review_result() -> Value {
        let row = json!({"id":"rule","severity":"info","category":"layout","message":"First",
            "suggestion":"Consider spacing","titles":["A"],"vertexIds":["v1"],"fixWith":[]});
        let mut other = row.clone();
        other["vertexIds"] = json!(["v2"]);
        other["message"] = json!("Second");
        json!({"modelId":"m","ok":true,"summary":{"ok":true,"errorCount":0,"warningCount":0,"infoCount":2},
            "translations":{"passed":true,"untranslated":[],"languages":["sv"]},
            "correctionTools":[], "findings":[row,other]})
    }

    fn expand(mut view: Value) -> Value {
        if let Some(hints) = view
            .as_object_mut()
            .unwrap()
            .remove("passedNamingHintsByObjectType")
        {
            for row in view["namingChecks"].as_array_mut().unwrap() {
                if row["pass"] == true {
                    row["hint"] = hints[row["objectType"].as_str().unwrap()].clone();
                }
            }
        }
        if let Some(fields) = view
            .as_object_mut()
            .unwrap()
            .remove("sharedFieldsForAllFindings")
        {
            for row in view["findings"].as_array_mut().unwrap() {
                row.as_object_mut()
                    .unwrap()
                    .extend(fields.as_object().unwrap().clone());
            }
        }
        view
    }

    /// Local captures stay outside the repository. Never print customer content.
    #[test]
    #[ignore = "requires a private local capture window"]
    fn measure_captured_read_views() {
        let folder = std::path::PathBuf::from(std::env::var_os("IMS_CAPTURE_DIR").unwrap());
        let first: usize = std::env::var("IMS_CAPTURE_FIRST").unwrap().parse().unwrap();
        let last: usize = std::env::var("IMS_CAPTURE_LAST").unwrap().parse().unwrap();
        let mut totals = std::collections::BTreeMap::new();
        for index in first..=last {
            let bytes = std::fs::read(folder.join(format!("{index:05}.req.json"))).unwrap();
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            for message in request["messages"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .take_while(|m| m["role"] == "tool")
            {
                let name = message["tool_name"].as_str().unwrap();
                if !matches!(name, "propose_model_from_text" | "review_process_model") {
                    continue;
                }
                let text = message["content"].as_str().unwrap();
                let stats = totals.entry(name.to_string()).or_insert([0usize; 4]);
                stats[0] += 1;
                stats[2] += text.len();
                stats[3] += text.len();
                let Ok(input) = serde_json::from_str::<Value>(text) else {
                    continue;
                };
                let output = if name == "propose_model_from_text" {
                    let Some(out) = proposal(&input) else {
                        continue;
                    };
                    out
                } else {
                    let mut view = input.clone();
                    if review(&mut view, input["modelId"].as_str().unwrap_or_default()).is_none() {
                        continue;
                    }
                    view.to_string()
                };
                assert!(output.len() < text.len(), "capture {index}");
                assert!(
                    expand(serde_json::from_str(&output).unwrap()) == input,
                    "capture {index}"
                );
                stats[1] += 1;
                stats[3] -= text.len() - output.len();
            }
        }
        assert!(!totals.is_empty());
        for (name, [calls, changed, before, after]) in totals {
            println!("{name}: {calls} calls, {changed} compacted, {before} -> {after} bytes");
        }
    }

    #[test]
    fn read_views_round_trip_without_lookups() {
        let original = proposal_result();
        let text = proposal(&original).unwrap();
        let view: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(view["namingChecks"][1], original["namingChecks"][1]);
        assert_eq!(expand(view), original);
        let mut view = review_result();
        review(&mut view, "m").unwrap();
        assert!(view.to_string().len() < review_result().to_string().len());
        assert_eq!(expand(view), review_result());
    }

    #[test]
    fn missing_fields_conflicts_and_unfamiliar_shapes_keep_the_original() {
        for (path, value) in [
            ("/proposalId", Value::Null),
            ("/namingChecks/0/hint", json!("different")),
            ("/namingChecks/0/pass", Value::Null),
            ("/namingChecks/1/pass", json!(true)),
        ] {
            let mut input = proposal_result();
            *input.pointer_mut(path).unwrap() = value;
            assert!(proposal(&input).is_none());
        }
        let mut input = proposal_result();
        input["partial"] = json!(true);
        assert!(proposal(&input).is_none());
        for (path, value) in [
            ("/modelId", json!("other")),
            ("/ok", json!(false)),
            ("/summary/errorCount", json!(1)),
            ("/summary/warningCount", json!(1)),
            ("/summary/infoCount", json!(3)),
            ("/translations/passed", json!(false)),
            ("/findings/1/severity", json!("warning")),
            ("/findings/1/suggestion", json!("other")),
            ("/findings/0/vertexIds", Value::Null),
        ] {
            let mut input = review_result();
            *input.pointer_mut(path).unwrap() = value;
            let mut view = input.clone();
            assert!(review(&mut view, "m").is_none());
            assert_eq!(view, input);
        }
    }
}
