#![allow(dead_code)]
pub const CONSUME_TOOL_NAMES: &[&str] = &[
    "list_repositories",
    "find_models",
    "search_symbols",
    "describe_model",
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
    "list_repository_items",
    DUPLICATES_TOOL,
];

/// Offered only when the modelM8 that answers has it; older releases do not.
pub const DUPLICATES_TOOL: &str = "find_duplicate_objects";

pub fn is_consume_tool(name: &str) -> bool {
    CONSUME_TOOL_NAMES.contains(&name)
}

/// Tools in the full modelM8 catalog that only read. Every other tool needs the
/// user's confirmation, including tools this list does not know about yet.
/// `execute_relation` is deliberately absent: it runs a script supplied by the model.
pub const READ_ONLY_TOOL_NAMES: &[&str] = &[
    "check_titles",
    "validate_ims_proposal",
    "verify_ims_symbol",
    "describe_model",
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
    "get_canvas_vertex",
    "get_configuration_template",
    "get_controlling_documents",
    "get_description_type",
    "get_detail_process_scope",
    "get_directory",
    "get_document_content",
    "get_document_root",
    "get_document_type",
    "get_list",
    "get_lists",
    "get_matrices",
    "get_matrix",
    "get_methodology",
    "get_model_context",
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
    "get_timestamp",
    "get_vertex_properties",
    "get_write_scope",
    "list_allowed_types",
    "list_canvas_vertices",
    "list_configuration_templates",
    "list_description_types",
    "list_directories",
    "list_document_roots",
    "list_document_sources",
    "list_document_types",
    "list_languages",
    "list_layers",
    "list_model_contexts",
    "list_model_versions",
    "list_orphan_symbols",
    "list_relations",
    "list_repositories",
    "list_repository_items",
    "list_symbol_versions",
    "list_timestamps",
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
    "find_duplicate_objects",
    "verify_document_links",
    "verify_handoffs",
    "verify_process_coverage",
];

pub fn is_read_only_tool(name: &str) -> bool {
    READ_ONLY_TOOL_NAMES.contains(&name)
}

/// Every changing call may be approved for the rest of a chat: approving all changes
/// means all of them, removals, unlocking and scripts included.
pub fn is_session_approvable_tool(_name: &str) -> bool {
    true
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
                "name": "describe_model",
                "description": "What is in a model of any type: its symbols and the connections between them. Use it for models that are not processes.",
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
        },
        {
            "type": "function",
            "function": {
                "name": "list_repository_items",
                "description": "The whole list of one kind of thing in a repository: roles, applications, requirements or any other object type, processes, or linked documents. Complete or it fails.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "kind": { "type": "string", "description": "roller, applikationer, krav, dokument, processer or an object type" },
                        "documentType": { "type": "string", "description": "For documents: only this type" }
                    },
                    "required": ["repositoryId", "kind"]
                }
            }
        },
        {
            "type": "function",
            "function": {
                "name": "find_duplicate_objects",
                "description": "Find roles, applications, document objects and document links that have the same name in any language (case and spacing ignored). Lists each group with titles per language, where each member is placed and which to keep. Read-only. ok is false while any group exists.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "repositoryId": { "type": "string" },
                        "objectTypes": { "type": "array", "items": { "type": "string" }, "description": "Default: role, application, core_document" },
                        "includeObjects": { "type": "boolean" },
                        "includeDocumentLinks": { "type": "boolean" }
                    },
                    "required": ["repositoryId"]
                }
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
    fn approval_for_a_session_covers_every_changing_call() {
        for name in [
            "delete_model",
            "unlock_repository",
            "execute_relation",
            "create_repository",
            "update_repository",
            "move_canvas_vertices",
            "a_new_tool",
        ] {
            assert!(is_session_approvable_tool(name), "{name}");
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
