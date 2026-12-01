#![allow(dead_code)]
pub const CONSUME_TOOL_NAMES: &[&str] = &[
    "list_repositories",
    "find_models",
    "search_symbols",
    "describe_process",
    "review_process_model",
    "describe_role",
    "find_symbol_usage",
    "get_roles_and_responsibilities",
    "search_documents",
    "get_object_documents",
    "list_document_roots",
    "list_document_types",
    "list_document_sources",
    "get_write_scope",
];

pub fn is_consume_tool(name: &str) -> bool {
    CONSUME_TOOL_NAMES.contains(&name)
}

/// Tools in the full modelM8 catalog that only read. Every other tool needs the
/// user's confirmation, including tools this list does not know about yet.
/// `execute_relation` is deliberately absent: it runs a script supplied by the model.
pub const READ_ONLY_TOOL_NAMES: &[&str] = &[
    "describe_process",
    "describe_process_map",
    "describe_role",
    "describe_role_introduction",
    "execute_list",
    "execute_matrix",
    "execute_query",
    "find_models",
    "find_symbol_usage",
    "get_api_versions",
    "get_breakdowns",
    "get_controlling_documents",
    "get_detail_process_scope",
    "get_directory",
    "get_document_content",
    "get_list",
    "get_lists",
    "get_matrices",
    "get_matrix",
    "get_methodology",
    "get_model_descriptions",
    "get_model_properties",
    "get_model_version",
    "get_navigation_tree",
    "get_object_documents",
    "get_process_flow",
    "get_process_overview",
    "get_relation",
    "get_relation_script",
    "get_repository",
    "get_roles_and_responsibilities",
    "get_symbol_descriptions",
    "get_symbol_properties",
    "get_vertex_properties",
    "get_write_scope",
    "list_allowed_types",
    "list_description_types",
    "list_directories",
    "list_document_roots",
    "list_document_sources",
    "list_document_types",
    "list_languages",
    "list_layers",
    "list_model_versions",
    "list_orphan_symbols",
    "list_relations",
    "list_repositories",
    "list_symbol_versions",
    "list_untranslated_symbols",
    "propose_model_from_document",
    "propose_model_from_text",
    "propose_process_map_from_models",
    "resolve_branching_object_type",
    "resolve_documents",
    "resolve_symbols",
    "review_process_model",
    "search_documents",
    "search_symbols",
    "validate_against_methodology",
    "validate_process_map_bridges",
    "verify_document_links",
    "verify_handoffs",
    "verify_process_coverage",
];

pub fn is_read_only_tool(name: &str) -> bool {
    READ_ONLY_TOOL_NAMES.contains(&name)
}

/// Changes the user may approve for the rest of a chat. Like the read-only list,
/// this names every tool, judged by what modelM8 does rather than by the name.
/// Asked about one at a time are removals and unlocking, `retarget_vertex_symbol`
/// and `move_canvas_vertices` (which delete and recreate canvas objects),
/// `accept_draft_model` (which archives the draft and writes to another
/// repository), `update_swimlane_settings` (which replaces the settings),
/// `create_model_version` and `update_model_version` (which set any workflow
/// state), `execute_relation` (which runs any script), `create_repository` and
/// tools JAIne does not know.
const SESSION_APPROVABLE_TOOL_NAMES: &[&str] = &[
    "add_process_step",
    "apply_model_proposal",
    "confirm_translations",
    "create_breakdown",
    "create_canvas_edge",
    "create_description_type",
    "create_document_root",
    "create_document_type",
    "create_layer",
    "create_process_map",
    "create_process_model",
    "link_breakdown",
    "link_document",
    "lock_write_repository",
    "place_in_swimlane",
    "reuse_symbol",
    "set_activity_controls",
    "set_activity_performer",
    "set_activity_used_by",
    "set_step_io",
    "update_canvas_edges",
    "update_model_description",
    "update_symbol_description",
    "update_titles",
];

pub fn is_session_approvable_tool(name: &str) -> bool {
    SESSION_APPROVABLE_TOOL_NAMES.contains(&name)
}

/// Drops schema boilerplate that tells a model nothing but is sent with every
/// request: draft declarations, and the long pattern that spells out what
/// `format: uuid` already says. modelM8 still validates the arguments.
pub fn compact_schemas(schemas: &mut serde_json::Value) {
    match schemas {
        serde_json::Value::Object(map) => {
            if map.get("$schema").is_some_and(serde_json::Value::is_string) {
                map.remove("$schema");
            }
            if map.get("format").and_then(serde_json::Value::as_str) == Some("uuid")
                && map.get("pattern").is_some_and(serde_json::Value::is_string)
            {
                map.remove("pattern");
            }
            map.values_mut().for_each(compact_schemas);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(compact_schemas),
        _ => {}
    }
}

pub fn tools_json() -> serde_json::Value {
    serde_json::json!([
        {
            "type": "function",
            "function": {
                "name": "list_repositories",
                "description": "List all repositories the API key can see",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "maxResults": { "type": "string" },
                        "projection": { "type": "string", "enum": ["DEFAULT", "ALL", "SIMPLE"] }
                    }
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "find_models",
                "description": "List/find process or swimlane models in a repository (optional title filter)",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "query": { "type": "string", "description": "Title substring" },
                        "modelType": { "type": "string", "description": "process | swimlane" },
                        "maxResults": { "type": "string" }
                    },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_symbols",
                "description": "Search symbols in one repository. Filter with objectType: activity, role, application, businessObject, process, position, organisation, or|vägval. Optional query = title substring; leave it out to list all of a kind, and never put the kind itself (such as roller) in it.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "query": { "type": "string" },
                        "title": { "type": "string", "description": "Alias for query" },
                        "objectType": { "type": "string", "description": "activity | role | application | businessObject | process | position | organisation | or" },
                        "modelId": { "type": "string" },
                        "maxResults": { "type": "string" }
                    },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "describe_process",
                "description": "Describe a process model: activities, I/O, RACI. Requires modelId (from find_models).",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "modelId": { "type": "string" }
                    },
                    "required": ["repositoryId", "modelId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "review_process_model",
                "description": "Review a process model for methodology and layout findings. Requires modelId; optionally include detailModelIds for process-map scope checks.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "modelId": { "type": "string" },
                        "detailModelIds": { "type": "array", "items": { "type": "string" } },
                        "layoutMode": { "type": "string", "enum": ["linear", "parallelTracks", "peerRows", "threeBand", "auto"] }
                    },
                    "required": ["repositoryId", "modelId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "describe_role",
                "description": "What is this role responsible for? Pass titleQuery (e.g. Kundansvarig) or symbolId. Returns processes, activities, IT-stöd, controlling docs + summaryText.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "titleQuery": { "type": "string", "description": "Role title, e.g. Handläggare" },
                        "symbolId": { "type": "string" }
                    },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "find_symbol_usage",
                "description": "Where is a role/object used? Lists models and RACI-responsible activities. Prefer for “vilka aktiviteter har roll X?”",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "titleQuery": { "type": "string" },
                        "symbolId": { "type": "string" },
                        "enrich": { "type": "string", "enum": ["basic", "full"] }
                    },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_roles_and_responsibilities",
                "description": "RACI for one model: performers + activities with responsible/applications",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "modelId": { "type": "string" }
                    },
                    "required": ["repositoryId", "modelId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "search_documents",
                "description": "Search MT documents in a repository. For a broad list use query '-'. Filter with a title substring when possible.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "query": { "type": "string" },
                        "maxResults": { "type": "number" }
                    },
                    "required": ["repositoryId", "query"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_object_documents",
                "description": "Document links attached to a symbol and/or model",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "symbolId": { "type": "string" },
                        "modelId": { "type": "string" }
                    },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_document_roots",
                "description": "List document roots (base folders/URLs) in a repository",
                "parameters": {
                    "type": "object",
                    "properties": { "repositoryId": { "type": "string" } },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_document_types",
                "description": "List document types in a repository",
                "parameters": {
                    "type": "object",
                    "properties": { "repositoryId": { "type": "string" } },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "list_document_sources",
                "description": "List document sources in a repository",
                "parameters": {
                    "type": "object",
                    "properties": { "repositoryId": { "type": "string" } },
                    "required": ["repositoryId"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "get_write_scope",
                "description": "Show modelM8 write-scope lock. If search_documents fails with Write blocked, call this — document POST-reads require the locked repositoryId while writes are enabled.",
                "parameters": { "type": "object", "properties": {} }
            }
        }
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_tool_names_are_consume() {
        for name in CONSUME_TOOL_NAMES {
            assert!(is_consume_tool(name));
        }
    }

    #[test]
    fn approval_for_a_session_never_covers_removals_or_arbitrary_scripts() {
        for name in SESSION_APPROVABLE_TOOL_NAMES {
            assert!(!is_read_only_tool(name), "{name}");
            assert!(
                !["delete_", "unlink_", "unlock_"]
                    .iter()
                    .any(|prefix| name.starts_with(prefix)),
                "{name}"
            );
        }
        for name in [
            "accept_draft_model",
            "create_model_version",
            "create_repository",
            "update_model_version",
            "update_swimlane_settings",
            "execute_relation",
            "move_canvas_vertices",
            "retarget_vertex_symbol",
            "a_new_tool",
        ] {
            assert!(!is_session_approvable_tool(name), "{name}");
        }
    }

    #[test]
    fn compacting_schemas_keeps_everything_a_model_can_use() {
        let uuid = serde_json::json!({"type": "string", "format": "uuid",
            "pattern": "^uuid$", "description": "UUID"});
        // Properties may be called like the keywords that are dropped.
        let mut schemas = serde_json::json!([{"function": {"name": "t", "parameters": {
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "required": ["pattern"],
            "properties": {
                "pattern": {"type": "string", "pattern": "^a+$"},
                "format": {"type": "string"},
                "$schema": {"type": "string"},
                "ids": {"type": "array", "items": uuid},
            },
        }}}]);
        compact_schemas(&mut schemas);
        assert_eq!(
            schemas,
            serde_json::json!([{"function": {"name": "t", "parameters": {
                "type": "object",
                "required": ["pattern"],
                "properties": {
                    "pattern": {"type": "string", "pattern": "^a+$"},
                    "format": {"type": "string"},
                    "$schema": {"type": "string"},
                    "ids": {"type": "array", "items": {
                        "type": "string", "format": "uuid", "description": "UUID"}},
                },
            }}}])
        );
    }

    #[test]
    fn only_known_reading_tools_skip_confirmation() {
        for name in CONSUME_TOOL_NAMES {
            assert!(is_read_only_tool(name), "{name}");
        }
        for name in [
            "apply_model_proposal",
            "create_repository",
            "delete_model",
            "execute_relation",
            "link_document",
            "lock_write_repository",
            "unlock_write_repository",
            "update_titles",
            "a_tool_added_later",
        ] {
            assert!(!is_read_only_tool(name), "{name}");
        }
    }

    #[test]
    fn tool_schemas_match_names() {
        let tools = tools_json();
        let names: Vec<&str> = tools
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        assert_eq!(names.len(), CONSUME_TOOL_NAMES.len());
        for name in CONSUME_TOOL_NAMES {
            assert!(names.contains(name), "missing schema for {}", name);
        }
    }
}
