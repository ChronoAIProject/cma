//! Pure MCP description and structured-result JSON shaping.
use serde_json::{json, Value};

/// One MCP tool's published description and behaviour hints.
///
/// Each hint is stated per tool rather than derived from a shared flag, so a
/// tool whose hints do not follow the existing pattern needs no special case.
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// The argument schema's component name in the caller's schema document.
    pub schema: &'static str,
    pub read_only: bool,
    pub destructive: bool,
    pub idempotent: bool,
    pub open_world: bool,
}

pub fn describe(tool: &ToolSpec, definitions: &Value) -> Value {
    let mut schema = definitions[tool.schema].clone();
    schema["$defs"] = definitions.clone();
    json!({
        "name": tool.name,
        "description": tool.description,
        "inputSchema": schema,
        "annotations": {
            "readOnlyHint": tool.read_only,
            "destructiveHint": tool.destructive,
            "idempotentHint": tool.idempotent,
            "openWorldHint": tool.open_world,
        },
    })
}
pub fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, value) in object {
                if key == "$ref" {
                    if let Some(reference) = value
                        .as_str()
                        .and_then(|value| value.strip_prefix("#/components/schemas/"))
                    {
                        *value = format!("#/$defs/{reference}").into();
                    }
                } else {
                    rewrite_refs(value);
                }
            }
        }
        Value::Array(values) => {
            for value in values {
                rewrite_refs(value);
            }
        }
        _ => {}
    }
}

/// The MCP result for a tool's structured value, mirrored as text content.
///
/// Wrapping happens per call site rather than once for every tool because
/// `readEventAttachment` needs a content-only result without
/// `structuredContent`.
pub fn envelope(value: Value) -> Value {
    json!({"content":[{"type":"text","text":value.to_string()}],"structuredContent":value,"isError":false})
}
