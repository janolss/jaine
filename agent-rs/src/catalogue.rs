//! The tool catalogue written as one signature per tool. A JSON schema repeats
//! its keywords for every argument, which doubles what is sent with every request.

use serde_json::{Map, Value};

/// Explains the format to the model that reads it.
pub(crate) const LEGEND: &str = "Verktygskatalog, ett verktyg per rad: \
namn(argument: typ «beskrivning», valfritt?: typ=standardvärde) — vad verktyget gör. \
str, int, num, bool, [typ] är en lista, {…} ett objekt, {*: typ} ett objekt med fria \
nycklar och a|b alternativ. uuid är en UUID; repositoryId är repots UUID. arguments är \
ett JSON-objekt med argumentens namn.";

/// Argument descriptions that say nothing the legend and the type do not.
const IMPLIED: [&str; 2] = ["UUID", "Repository UUID, or draft alias where supported"];

/// Writes tools given as `{name, description, parameters}`, one per line. Schema
/// constructs without a short form are kept as JSON.
pub(crate) fn signatures(tools: &Value) -> String {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| {
            let arguments = fields(&tool["parameters"]);
            let name = tool["name"].as_str().unwrap_or_default();
            match tool["description"].as_str() {
                Some(description) => format!("{name}({arguments}) — {}", one_line(description)),
                None => format!("{name}({arguments})"),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn fields(schema: &Value) -> String {
    let Some(properties) = schema["properties"].as_object() else {
        return String::new();
    };
    let required = schema["required"].as_array();
    properties
        .iter()
        .map(|(name, property)| {
            let optional = !required.is_some_and(|names| names.iter().any(|n| n == name));
            let mut text = format!(
                "{name}{}: {}",
                if optional { "?" } else { "" },
                kind(property)
            );
            if let Some(default) = property.get("default") {
                text.push_str(&format!("={default}"));
            }
            if let Some(description) = property["description"].as_str()
                && !IMPLIED.contains(&description)
            {
                text.push_str(&format!(" «{}»", one_line(description)));
            }
            text
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn kind(schema: &Value) -> String {
    let Some(map) = schema.as_object() else {
        return schema.to_string();
    };
    if let Some(values) = map.get("enum").and_then(Value::as_array) {
        return joined(values.iter().map(Value::to_string));
    }
    for choice in ["anyOf", "oneOf"] {
        if let Some(options) = map.get(choice).and_then(Value::as_array) {
            return joined(options.iter().map(kind));
        }
    }
    // Constructs that change the meaning of a type are shown as they are.
    if ["$ref", "allOf", "not", "const"]
        .iter()
        .any(|key| map.contains_key(*key))
    {
        return schema.to_string();
    }
    match map.get("type") {
        Some(Value::String(name)) => named(name, map, schema),
        Some(Value::Array(names)) => joined(
            names
                .iter()
                .filter_map(Value::as_str)
                .map(|name| named(name, map, schema)),
        ),
        _ if map.contains_key("properties") => object(map, schema),
        _ => "any".into(),
    }
}

fn joined(options: impl Iterator<Item = String>) -> String {
    options.collect::<Vec<_>>().join("|")
}

fn named(name: &str, map: &Map<String, Value>, schema: &Value) -> String {
    match name {
        "string" => match map.get("format").and_then(Value::as_str) {
            Some("uuid") => "uuid".into(),
            Some(format) => format!("str({format})"),
            None => "str".into(),
        },
        "integer" => "int".into(),
        "number" => "num".into(),
        "boolean" => "bool".into(),
        "array" => format!("[{}]", map.get("items").map_or("any".into(), kind)),
        "object" => object(map, schema),
        other => other.into(),
    }
}

fn object(map: &Map<String, Value>, schema: &Value) -> String {
    if map
        .get("properties")
        .and_then(Value::as_object)
        .is_some_and(|p| !p.is_empty())
    {
        return format!("{{{}}}", fields(schema));
    }
    match map.get("additionalProperties") {
        Some(values @ Value::Object(inner)) if !inner.is_empty() => {
            format!("{{*: {}}}", kind(values))
        }
        _ => "object".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_signature_keeps_names_types_requirements_and_descriptions() {
        let tools = json!([{
            "name": "update_titles",
            "description": "Update titles.\n  Batch with items.",
            "parameters": {"type": "object", "required": ["repositoryId", "mode"], "properties": {
                "repositoryId": {"type": "string",
                    "description": "Repository UUID, or draft alias where supported"},
                "languageId": {"type": "string", "format": "uuid", "description": "UUID"},
                "mode": {"enum": ["linear", "banded"]},
                "limit": {"type": "integer", "default": 20, "maximum": 500,
                    "description": "Max results"},
                "items": {"type": "array", "items": {"type": "object", "required": ["title"],
                    "properties": {"title": {"type": "string"},
                        "weight": {"type": "number"}, "done": {"type": "boolean"}}}},
                "titles": {"type": "object", "additionalProperties": {"type": "string"}},
                "body": {"type": "object", "additionalProperties": {}},
                "source": {"anyOf": [{"type": "string", "format": "uri"}, {"type": "null"}]},
                "raw": {"$ref": "#/x"},
                "free": {"description": "Anything"}
            }}
        }, {"name": "get_write_scope", "parameters": {"type": "object", "properties": {}}}]);
        assert_eq!(
            signatures(&tools),
            "update_titles(repositoryId: str, languageId?: uuid, mode: \"linear\"|\"banded\", \
             limit?: int=20 «Max results», items?: [{title: str, weight?: num, done?: bool}], \
             titles?: {*: str}, body?: object, source?: str(uri)|null, \
             raw?: {\"$ref\":\"#/x\"}, free?: any «Anything») — Update titles. Batch with items.\n\
             get_write_scope()"
        );
        assert_eq!(signatures(&json!([])), "");
    }
}
