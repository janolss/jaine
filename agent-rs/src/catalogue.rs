//! The tool catalogue written as one signature per tool. A JSON schema repeats
//! its keywords for every argument, which doubles what is sent with every request.

use serde_json::{Map, Value};

/// Explains the format to the model that reads it.
pub(crate) const LEGEND: &str = "Tool catalogue, one tool per line: \
name(argument: type «description», optional?: type=default) — what the tool does. \
Types are str, int, num, bool; [type] is a list, {…} an object, {*: type} an object with \
free keys, and a|b alternatives. uuid is a UUID. repositoryId is the repository's UUID, \
or a draft alias where the tool supports it. A tool may instead show its arguments as a \
JSON schema. arguments is a JSON object keyed by argument name.";

/// Writes tools given as `{name, description, parameters}`, one per line. A tool
/// whose schema the short form cannot express keeps its JSON schema.
pub(crate) fn signatures(tools: &Value) -> String {
    tools
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| {
            let parameters = &tool["parameters"];
            let arguments = if needs_json(parameters) || shapeless(parameters) {
                format!("JSON-schema {parameters}")
            } else {
                fields(parameters)
            };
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

/// Whether a schema uses references or combines constraints with a shape.
fn needs_json(schema: &Value) -> bool {
    match schema {
        Value::Object(map) => {
            let has = |key: &str| map.contains_key(key);
            [
                "$ref",
                "$defs",
                "definitions",
                "allOf",
                "not",
                "const",
                "if",
                "patternProperties",
            ]
            .iter()
            .any(|key| has(key))
                || ((has("anyOf") || has("oneOf")) && (has("type") || has("properties")))
                || map.iter().any(|(key, value)| match key.as_str() {
                    // Property names are free; only their schemas are inspected.
                    "properties" => value
                        .as_object()
                        .is_some_and(|properties| properties.values().any(needs_json)),
                    "default" | "enum" => false,
                    _ => needs_json(value),
                })
        }
        Value::Array(items) => items.iter().any(needs_json),
        _ => false,
    }
}

/// Arguments described without naming them, which would otherwise read as none.
fn shapeless(parameters: &Value) -> bool {
    !parameters["properties"].is_object()
        && (parameters.get("anyOf").is_some()
            || parameters.get("oneOf").is_some()
            || parameters["additionalProperties"]
                .as_object()
                .is_some_and(|values| !values.is_empty()))
}

/// Descriptions that say nothing the legend and the type do not.
fn implied(name: &str, kind: &str, description: &str) -> bool {
    (description == "UUID" && kind == "uuid")
        || (name == "repositoryId"
            && description == "Repository UUID, or draft alias where supported")
}

/// The type of a schema inside another one, with its description.
fn nested(schema: &Value) -> String {
    let kind = kind(schema);
    match schema["description"].as_str() {
        Some(description) if !implied("", &kind, description) => {
            format!("{kind} «{}»", one_line(description))
        }
        _ => kind,
    }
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
            let kind = kind(property);
            let mut text = format!("{name}{}: {kind}", if optional { "?" } else { "" });
            if let Some(default) = property.get("default") {
                text.push_str(&format!("={default}"));
            }
            if let Some(description) = property["description"].as_str()
                && !implied(name, &kind, description)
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
            return joined(options.iter().map(nested));
        }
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
        "array" => format!("[{}]", map.get("items").map_or("any".into(), nested)),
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
            format!("{{*: {}}}", nested(values))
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
                "targetId": {"type": "string",
                    "description": "Repository UUID, or draft alias where supported"},
                "languageId": {"type": "string", "format": "uuid", "description": "UUID"},
                "code": {"type": "string", "description": "UUID"},
                "mode": {"enum": ["linear", "banded"]},
                "limit": {"type": "integer", "default": 20, "maximum": 500,
                    "description": "Max results"},
                "items": {"type": "array", "items": {"type": "object", "required": ["title"],
                    "properties": {"title": {"type": "string"}, "const": {"type": "number"},
                        "done": {"type": "boolean"}}}},
                "dates": {"type": "array",
                    "items": {"type": "string", "description": "ISO date"}},
                "titles": {"type": "object", "additionalProperties": {"type": "string"}},
                "body": {"type": "object", "additionalProperties": {}},
                "source": {"anyOf": [
                    {"type": "string", "format": "uri", "description": "Link"},
                    {"type": "null"}]},
                "free": {"description": "Anything"}
            }}
        }, {"name": "get_write_scope", "parameters": {"type": "object", "properties": {}}}]);
        assert_eq!(
            signatures(&tools),
            "update_titles(repositoryId: str, \
             targetId?: str «Repository UUID, or draft alias where supported», \
             languageId?: uuid, code?: str «UUID», mode: \"linear\"|\"banded\", \
             limit?: int=20 «Max results», items?: [{title: str, const?: num, done?: bool}], \
             dates?: [str «ISO date»], titles?: {*: str}, body?: object, \
             source?: str(uri) «Link»|null, free?: any «Anything») \
             — Update titles. Batch with items.\n\
             get_write_scope()"
        );
        assert_eq!(signatures(&json!([])), "");
    }

    #[test]
    fn a_schema_without_a_short_form_is_kept_as_json() {
        for parameters in [
            json!({"type": "object", "properties": {"node": {"$ref": "#/$defs/Node"}},
                "$defs": {"Node": {"type": "string"}}}),
            json!({"type": "object", "properties": {"id": {"type": "string"}},
                "anyOf": [{"required": ["id"]}]}),
            json!({"oneOf": [{"type": "object", "properties": {"a": {"type": "string"}}}],
                "type": "object"}),
            json!({"type": "object", "properties": {"deep": {"type": "array",
                "items": {"allOf": [{"type": "string"}]}}}}),
            json!({"oneOf": [{"required": ["a"]}, {"required": ["b"]}]}),
            json!({"type": "object", "additionalProperties": {"type": "string"}}),
        ] {
            let tools = json!([{"name": "tool", "description": "Does it.",
                "parameters": parameters}]);
            assert_eq!(
                signatures(&tools),
                format!("tool(JSON-schema {parameters}) — Does it.")
            );
        }
    }
}
