//! Which modelM8 tools are loaded into a worker's requests (their schemas are a large
//! part of every request). This only decides what is described to the model; what may
//! run is still decided by the gate.
//!
//! modelM8 marks which activities each tool is basic for; the phase says which
//! activities it does. The set is chosen when a worker starts and keeps its order. A
//! tool loaded later is added last, so the earlier part of the list stays the same.

use serde_json::{Value, json};

use super::context::Phase;
use super::engine::Mode;
use crate::mcp::BASE_FOR;

pub(super) const ACTIVATE: &str = "ims_activate_tools";
/// JAIne locks the approved repository itself, so these are never described to the model.
/// A call to one is still answered by the gate.
pub(super) const MANAGED: [&str; 2] = ["lock_write_repository", "get_write_scope"];

// Loading a tool in the middle of a conversation makes the model server read the whole
// history again. These are what a build is known to need late, so they are loaded from the
// start: the tools that correct review findings and, after the pilot, the overview maps.
const CORRECTIONS: [&str; 11] = [
    "describe_model",
    "resolve_branching_object_type",
    "retarget_vertex_symbol",
    "set_activity_performer",
    "set_activity_controls",
    "set_activity_used_by",
    "create_canvas_edge",
    "delete_canvas_edge",
    "delete_canvas_vertex",
    "update_canvas_edges",
    "move_canvas_vertices",
];
const OVERVIEW: [&str; 15] = [
    "find_duplicate_objects",
    "merge_duplicate_objects",
    "merge_duplicate_documents",
    "create_process_map",
    "create_symbol",
    "reuse_symbol",
    "describe_process_map",
    "get_detail_process_scope",
    "validate_process_map_bridges",
    "verify_handoffs",
    "get_navigation_tree",
    "verify_process_coverage",
    "list_orphan_symbols",
    "link_breakdown",
    "get_breakdowns",
];

/// Whether a tool is one of those loaded before it is known to be needed.
pub(super) fn loaded_ahead(tool: &str) -> bool {
    CORRECTIONS.contains(&tool) || OVERVIEW.contains(&tool)
}

fn name(tool: &Value) -> &str {
    tool["function"]["name"].as_str().unwrap_or("")
}

/// Whether the whole catalogue is loaded, for comparing runs.
pub(super) fn full_catalogue() -> bool {
    std::env::var("JAINE_IMS_TOOLS").is_ok_and(|v| v.eq_ignore_ascii_case("full"))
}

/// modelM8 lets a composite tool create its model when none is named. In an IMS run JAIne
/// only allows one the run created and tracks, so the model is made first and named.
fn require_target_model(tool: &mut Value) {
    let name = name(tool).to_owned();
    if !matches!(name.as_str(), "apply_model_proposal" | "create_process_map") {
        return;
    }
    let Some(parameters) = tool.pointer_mut("/function/parameters") else {
        return;
    };
    if let Some(model) = parameters.pointer_mut("/properties/modelId") {
        model["description"] = json!(
            "Required in an IMS run: first create the model with create_process_model (title, no body) and pass the modelId it returns. A call without it is refused."
        );
    }
    if let Some(parameters) = parameters.as_object_mut() {
        let required = parameters.entry("required").or_insert_with(|| json!([]));
        if let Some(required) = required.as_array_mut()
            && !required.iter().any(|r| r == "modelId")
        {
            required.push(json!("modelId"));
        }
    }
}

pub(super) struct Toolset {
    /// Every modelM8 tool a run may use, in catalogue order.
    allowed: Vec<Value>,
    /// JAIne's own tools and the source tools.
    own: Vec<Value>,
    /// Names loaded when the worker started.
    start: Vec<String>,
    /// Names loaded after that, in order.
    added: Vec<String>,
}

impl Toolset {
    pub(super) fn new(
        allowed: Vec<Value>,
        own: Vec<Value>,
        phase: Phase,
        mode: Mode,
        earlier: &[String],
        full: bool,
    ) -> Self {
        let allowed: Vec<Value> = allowed
            .into_iter()
            .filter(|tool| !MANAGED.contains(&name(tool)))
            .collect();
        // An older modelM8 marks nothing, and then everything is loaded.
        let marked = allowed.iter().any(|tool| tool.get(BASE_FOR).is_some());
        let basic = |tool: &Value| {
            tool[BASE_FOR]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|activity| {
                    phase.activities().contains(&activity)
                    // Settling unknown writes is reading back what was built.
                    || (mode == Mode::Reconcile && matches!(activity, "explore" | "review"))
                })
        };
        let needed_late = |tool: &Value| match phase {
            // Reading back after an unknown write corrects nothing.
            _ if mode == Mode::Reconcile => false,
            Phase::Prepare => false,
            Phase::Write { pilot } => {
                CORRECTIONS.contains(&name(tool)) || (!pilot && OVERVIEW.contains(&name(tool)))
            }
        };
        let start: Vec<String> = allowed
            .iter()
            .filter(|tool| full || !marked || basic(tool) || needed_late(tool))
            .map(|tool| name(tool).to_owned())
            .collect();
        let mut set = Self {
            allowed,
            own,
            start,
            added: Vec::new(),
        };
        for tool in earlier {
            set.activate(tool);
        }
        set
    }

    pub(super) fn is_active(&self, tool: &str) -> bool {
        self.start.iter().chain(&self.added).any(|n| n == tool)
    }

    pub(super) fn is_known(&self, tool: &str) -> bool {
        self.allowed.iter().any(|t| name(t) == tool)
    }

    /// Loads an allowed tool. True when it was not loaded before.
    pub(super) fn activate(&mut self, tool: &str) -> bool {
        if self.is_active(tool) || !self.is_known(tool) {
            return false;
        }
        self.added.push(tool.to_owned());
        true
    }

    /// Takes out the tools `keep` does not name, so that their schemas stop costing every
    /// request. A tool called later is loaded again by the call. Returns how many went.
    pub(super) fn prune(&mut self, keep: impl Fn(&str) -> bool) -> usize {
        let before = self.start.len() + self.added.len();
        self.start.retain(|n| keep(n));
        self.added.retain(|n| keep(n));
        before - self.start.len() - self.added.len()
    }

    fn definition(&self) -> Option<Value> {
        // The names listed are those not loaded at the start, so the text stays the same.
        let others: Vec<&str> = self
            .allowed
            .iter()
            .map(name)
            .filter(|n| !self.start.iter().any(|s| s == n))
            .collect();
        if others.is_empty() {
            return None;
        }
        Some(json!({"type": "function", "function": {
            "name": ACTIVATE,
            "description": format!("Only load missing tools from this catalogue. If a tool is already in your tool list, call it directly instead. Catalogue: {}", others.join(", ")),
            "parameters": {"type": "object", "properties": {"names": {"type": "array", "items": {"type": "string"}}}, "required": ["names"]}
        }}))
    }

    /// What is sent with the next request.
    pub(super) fn schemas(&self) -> Value {
        // Keep the prefix stable during recovery. The agent enforces the pause at dispatch.
        let find = |wanted: &String| self.allowed.iter().find(|t| name(t) == wanted).cloned();
        let mut tools = self.own.clone();
        tools.extend(self.definition());
        tools.extend(self.start.iter().filter_map(find));
        tools.extend(self.added.iter().filter_map(find));
        for tool in &mut tools {
            if let Some(tool) = tool.as_object_mut() {
                tool.remove(BASE_FOR);
            }
            require_target_model(tool);
        }
        let mut tools = Value::Array(tools);
        crate::tools::compact_schemas(&mut tools);
        tools
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lock_tools_are_never_offered() {
        for full in [false, true] {
            let allowed = vec![
                tool("get_write_scope"),
                tool("lock_write_repository"),
                tool("find_models"),
            ];
            let mut tools = Toolset::new(
                allowed,
                vec![],
                Phase::Write { pilot: true },
                Mode::Fresh,
                &[],
                full,
            );
            assert!(!tools.activate("lock_write_repository"));
            assert_eq!(names(&tools.schemas()), vec!["find_models"]);
        }
    }

    #[test]
    fn tools_that_runs_needed_late_do_not_change_the_list_later() {
        let late = [
            "describe_model",
            "resolve_branching_object_type",
            "retarget_vertex_symbol",
            "find_duplicate_objects",
            "merge_duplicate_objects",
            "merge_duplicate_documents",
        ];
        let allowed = late.map(|name| marked(name, &[])).to_vec();
        let mut tools = Toolset::new(
            allowed,
            vec![],
            Phase::Write { pilot: false },
            Mode::Fresh,
            &[],
            false,
        );
        let before = tools.schemas();
        for name in late {
            assert!(loaded_ahead(name));
            assert!(!tools.activate(name), "{name} is already loaded");
        }
        assert_eq!(tools.schemas(), before);
    }

    #[test]
    fn what_a_build_needs_late_is_loaded_from_the_start() {
        let at_start = |phase| {
            let allowed = ["find_models", "delete_canvas_edge", "get_navigation_tree", "create_symbol", "reuse_symbol"]
                .map(|name| json!({"type": "function", "function": {"name": name, "parameters": {}}, BASE_FOR: if name == "find_models" { json!(["explore", "review"]) } else { json!([]) }}))
                .to_vec();
            let tools = Toolset::new(allowed, vec![], phase, Mode::Fresh, &[], false);
            for name in ["create_symbol", "reuse_symbol"] {
                assert!(loaded_ahead(name));
                assert_eq!(
                    tools.is_active(name),
                    phase == Phase::Write { pilot: false }
                );
            }
            (
                tools.is_active("delete_canvas_edge"),
                tools.is_active("get_navigation_tree"),
            )
        };
        assert_eq!(at_start(Phase::Prepare), (false, false));
        assert_eq!(at_start(Phase::Write { pilot: true }), (true, false));
        assert_eq!(at_start(Phase::Write { pilot: false }), (true, true));
    }

    fn tool(name: &str) -> Value {
        json!({"type": "function", "function": {"name": name, "parameters": {}}})
    }

    fn names(schemas: &Value) -> Vec<&str> {
        schemas.as_array().unwrap().iter().map(name).collect()
    }

    fn marked(name: &str, activities: &[&str]) -> Value {
        let mut tool = tool(name);
        tool[BASE_FOR] = json!(activities);
        tool
    }

    fn set(phase: Phase, earlier: &[&str]) -> Toolset {
        let allowed = vec![
            marked("create_process_model", &["model"]),
            marked("find_models", &["explore", "model"]),
            tool("get_matrix"),
            marked("list_repositories", &["explore"]),
        ];
        let earlier: Vec<String> = earlier.iter().map(|s| (*s).to_owned()).collect();
        Toolset::new(
            allowed,
            vec![tool("ims_complete")],
            phase,
            Mode::Continue,
            &earlier,
            false,
        )
    }

    #[test]
    fn the_phase_decides_what_is_loaded_and_later_tools_come_last() {
        let mut tools = set(Phase::Prepare, &[]);
        assert_eq!(
            names(&tools.schemas()),
            ["ims_complete", ACTIVATE, "find_models", "list_repositories"]
        );
        let before = tools.schemas();
        assert!(tools.activate("get_matrix"));
        assert!(!tools.activate("get_matrix"));
        assert!(
            !tools.activate("delete_model"),
            "a tool outside the gate is never loaded"
        );
        let after = tools.schemas();
        assert_eq!(
            before.as_array().unwrap()[..],
            after.as_array().unwrap()[..4]
        );
        assert_eq!(names(&after).last(), Some(&"get_matrix"));
        // A restarted worker loads the same list.
        assert_eq!(set(Phase::Prepare, &["get_matrix"]).schemas(), after);
        assert!(set(Phase::Write { pilot: true }, &[]).is_active("create_process_model"));
        assert!(
            after
                .as_array()
                .unwrap()
                .iter()
                .all(|tool| tool.get(BASE_FOR).is_none()),
            "the marking is not sent"
        );
    }

    #[test]
    fn an_older_modelm8_without_marking_gets_the_whole_catalogue() {
        let allowed = vec![tool("find_models"), tool("get_matrix")];
        let tools = Toolset::new(allowed, vec![], Phase::Prepare, Mode::Fresh, &[], false);
        assert_eq!(names(&tools.schemas()), ["find_models", "get_matrix"]);
    }

    #[test]
    fn tools_not_used_lately_can_be_taken_out_and_loaded_again() {
        let mut tools = set(Phase::Prepare, &["get_matrix"]);
        assert_eq!(tools.prune(|tool| tool == "get_matrix"), 2);
        assert!(!tools.is_active("find_models") && tools.is_active("get_matrix"));
        assert!(names(&tools.schemas()).contains(&ACTIVATE));
        assert!(tools.activate("find_models"));
    }

    #[test]
    fn a_composite_tool_must_name_the_model_it_writes_to() {
        let mut apply = json!({"type": "function", "function": {"name": "apply_model_proposal", "parameters": {"type": "object", "properties": {"modelId": {"type": "string", "description": "otherwise creates new"}}, "required": ["repositoryId"]}}});
        require_target_model(&mut apply);
        assert_eq!(
            apply["function"]["parameters"]["required"],
            json!(["repositoryId", "modelId"])
        );
        assert!(
            apply["function"]["parameters"]["properties"]["modelId"]["description"]
                .as_str()
                .unwrap()
                .contains("create_process_model")
        );
        let mut other = tool("find_models");
        let before = other.clone();
        require_target_model(&mut other);
        assert_eq!(other, before);
    }
}
