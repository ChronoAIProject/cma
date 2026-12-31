use layer2_core::sandbox::{
    agent_access_catalog::{CatalogLookup, CatalogSearch},
    agent_access_tool::AgentAccessRequester,
};

use super::*;
use crate::request_rules::{retry_catalog, valid_catalog_selector, CatalogSelector};

pub(super) const NAME: &str = crate::request_rules::CATALOG_TOOL;

// formal: no decision — Return the fixed catalog tool schema and annotations.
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

// formal: core — Serde decodes CatalogLookup; async admission uses the validated original selector and retry_catalog selects the retryable refusal. | request_rules::valid_catalog_selector
pub(super) async fn invoke(
    state: &AccessState,
    requester: AgentAccessRequester,
    id: Value,
    arguments: Value,
) -> Response {
    let Ok(lookup) = serde_json::from_value::<CatalogLookup>(arguments) else {
        return rpc_error(id, -32602, "Invalid catalog selector");
    };
    let selector = match &lookup {
        CatalogLookup::Search { query, limit } => CatalogSelector::Query {
            text: query,
            limit: *limit,
        },
        CatalogLookup::CatalogId { catalog_id } => CatalogSelector::Id(catalog_id),
        CatalogLookup::Slug { slug } => CatalogSelector::Slug(slug),
    };
    if !valid_catalog_selector(selector) {
        return rpc_error(id, -32602, "Invalid catalog selector");
    }
    let outcome = match state.admission.search_catalog(requester, lookup).await {
        Ok(outcome) => outcome,
        Err(error) => {
            if !retry_catalog(access_error_kind(&error)) {
                return auth_error(state.problems, error);
            }
            CatalogSearch::Unavailable { retryable: true }
        }
    };
    let value = serde_json::to_value(outcome).expect("catalog outcomes are JSON values");
    result(id, reply(value))
}

// formal: no decision — Carry the supplied value in structured content and its JSON encoding in text content.
pub(super) fn reply(value: Value) -> Value {
    json!({
        "structuredContent": value,
        "content": [{"type": "text", "text": value.to_string()}],
    })
}
