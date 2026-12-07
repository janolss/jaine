//! Connects the run agent to the source library (`ims_sources`, B's adapter): the whole
//! assignment text, versioned sources and read tools, none of them behind the write gate.

use std::path::Path;

use serde_json::{Map, Value, json};
use uuid::Uuid;

use super::agent::{AgentContext, Sources};
use crate::simple_web::ims_sources;

pub(crate) struct Adapter;

fn ids(project_id: &str, manifest_id: &str) -> Result<(Uuid, Uuid), String> {
    let project = Uuid::parse_str(project_id).map_err(|_| "Ogiltigt projekt-ID".to_owned())?;
    let manifest = Uuid::parse_str(manifest_id).map_err(|_| "Ogiltigt manifest-ID".to_owned())?;
    Ok((project, manifest))
}

/// The tool definitions of `ims_sources` are `{name, description, inputSchema}`; the
/// provider wants function schemas.
fn function_schemas(defs: &Value) -> Vec<Value> {
    defs.as_array()
        .into_iter()
        .flatten()
        .map(|def| {
            json!({"type": "function", "function": {
                "name": def["name"], "description": def["description"], "parameters": def["inputSchema"]
            }})
        })
        .collect()
}

impl Sources for Adapter {
    fn context(&self, data: &Path, project_id: &str, manifest_id: &str) -> Result<AgentContext, String> {
        let (project, manifest) = ids(project_id, manifest_id)?;
        let context = ims_sources::agent_context(data, project, manifest)?;
        let mut summary = String::new();
        for source in context.manifest_summary["sources"].as_array().into_iter().flatten() {
            summary.push_str(&format!(
                "- {} (sourceId {}; {}; {} tecken)\n",
                source["name"].as_str().unwrap_or("?"),
                source["sourceId"].as_str().unwrap_or("?"),
                source["status"].as_str().unwrap_or("?"),
                source["chars"]
            ));
        }
        if summary.is_empty() {
            summary.push_str("(inga källfiler; uppdraget är hela underlaget)\n");
        }
        summary.push_str("Läs med ims_source_list, ims_source_search och ims_source_read (hela källan, i delar). En källa som inte är läsbar eller är avkortad står så i listan.");
        Ok(AgentContext {
            mission_text: context.mission_text,
            manifest_summary: summary,
            tools: function_schemas(&context.tool_defs),
        })
    }

    fn call(
        &self,
        data: &Path,
        project_id: &str,
        manifest_id: &str,
        tool: &str,
        args: Map<String, Value>,
    ) -> Result<String, String> {
        let (project, manifest) = ids(project_id, manifest_id)?;
        ims_sources::call_tool(data, project, manifest, tool, Value::Object(args)).map(|value| value.to_string())
    }

    fn verify(&self, data: &Path, project_id: &str, manifest_id: &str) -> Result<(), String> {
        let (project, manifest) = ids(project_id, manifest_id)?;
        let verified = ims_sources::verify_manifest(data, project, manifest)?;
        if verified.ok {
            Ok(())
        } else {
            Err(format!("ändrade eller saknade källor: {}", verified.changed.join(", ")))
        }
    }

    fn validate_refs(&self, data: &Path, project_id: &str, manifest_id: &str, refs: &[String]) -> Result<(), String> {
        let (project, manifest) = ids(project_id, manifest_id)?;
        let manifest = ims_sources::load_manifest(data, project, manifest)?;
        for id in refs {
            let parsed = Uuid::parse_str(id).map_err(|_| "Ogiltig källreferens")?;
            if !manifest.sources.iter().any(|source| source.source_id == parsed) {
                return Err(format!("Källreferensen {id} finns inte i körningens källmanifest"));
            }
        }
        Ok(())
    }
}
