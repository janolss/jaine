use serde_json::{Value, json};

pub const SERVER: &str = "synthetic-mcp";
pub const MCP_ID: &str = "synthetic-mcp-request-1";
pub const TOOL: &str = "synthetic_lookup";
pub const TOOL_ID: &str = "synthetic-tool-call-1";

pub fn sampling_request() -> Value {
    json!({
        "messages":[{"role":"user","content":{"type":"text","text":"synthetic-local-only"}}],
        "maxTokens":128,
        "tools":[{
            "name":TOOL,
            "description":"Synthetic lookup only",
            "inputSchema":{
                "type":"object","properties":{"id":{"type":"string"}},
                "required":["id"],"additionalProperties":false
            }
        }]
    })
}
