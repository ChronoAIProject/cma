use layer2_core::sandbox::{
    agent_access_catalog::{CatalogLookup, CatalogSearch},
    agent_access_tool::AgentAccessRequester,
};

use super::*;

pub(super) const NAME: &str = crate::request_rules::CATALOG_TOOL;

pub(super) fn tool() -> Value {
    json!({
        "name": NAME,
        "title": "Find requestable services",
        "description": "Find services the owner can review. Resolve a canonical catalog ID or slug before proposing access. On an exact unlisted result, preserve the draft without requesting access. An unavailable result can be retried.",
        "inputSchema": {
            "type": "object",
            "oneOf": [
                {
                    "required": ["query"], "additionalProperties": false,
                    "properties": {
                        "query": {"type": "string", "minLength": 1, "maxLength": 128},
                        "limit": {"type": "integer", "minimum": 1, "maximum": 20, "default": 10}
                    }
                },
                {
                    "required": ["catalog_id"], "additionalProperties": false,
                    "properties": {"catalog_id": {"type": "string", "pattern": "^[A-Za-z0-9_.:-]{1,128}$"}}
                },
                {
                    "required": ["slug"], "additionalProperties": false,
                    "properties": {"slug": {"type": "string", "pattern": "^[A-Za-z0-9_-]{1,128}$"}}
                }
            ]
        },
        "annotations": {
            "readOnlyHint": true, "destructiveHint": false, "idempotentHint": true,
            "openWorldHint": false
        }
    })
}

pub(super) async fn invoke(
    state: &AccessState,
    requester: AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let Ok(lookup) = serde_json::from_value::<CatalogLookup>(arguments) else {
        return rpc_error(id, -32602, "Invalid catalog selector");
    };
    if lookup.validate().is_err() {
        return rpc_error(id, -32602, "Invalid catalog selector");
    }
    let outcome = match state.admission.search_catalog(requester, lookup).await {
        Ok(outcome) => outcome,
        Err(AgentAccessError::Unavailable) => CatalogSearch::Unavailable { retryable: true },
        Err(error) => return auth_error(state.problems, error),
    };
    let value = serde_json::to_value(outcome).expect("catalog outcomes are JSON values");
    result(id, reply(value))
}

pub(super) fn reply(value: Value) -> Value {
    json!({
        "structuredContent": value,
        "content": [{"type": "text", "text": value.to_string()}],
    })
}
