use super::*;
use crate::request_rules::{deliverable_failure, installed_tool, DeliverableFailure};
use layer2_core::{
    document_artifacts::DocumentError,
    resource_access::{MembershipError, ResourceAccessError, ResourceAccessStoreError},
    sandbox::{
        agent_filesystem::AgentFileError,
        answer_deliverables::{DeliverableError, DeliverableResource},
        AgentReadError,
    },
};

// formal: core — A configured service alone may decode and verify the requested reference using the original capability. | request_rules::installed_tool
pub(super) async fn invoke(
    state: &AccessState,
    capability: &str,
    id: Value,
    arguments: Value,
) -> Response {
    let Ok(service) = installed_tool(state.deliverables.as_ref()) else {
        return rpc_error(id, -32602, "Unknown tool");
    };
    let resource: DeliverableResource = match serde_json::from_value(arguments) {
        Ok(resource) => resource,
        // The MCP envelope identifies a known tool. Keep its input refusal in
        // the tool result so the runtime can preserve the typed diagnostic.
        Err(_) => return result(id, failure(DeliverableError::Invalid)),
    };
    match service
        .describe_for_agent(state.auth.as_ref(), capability, resource)
        .await
    {
        Ok(deliverable) => result(
            id,
            json!({"content":[{"type":"text","text":format!(
            "Verified {} ({} bytes). Include this unchanged marker on a standalone line in the final answer that delivers it:\n{}\nLive files remain live and private; this does not publish a snapshot.",
            deliverable.reference.name, deliverable.reference.size_bytes, deliverable.marker,
        )}], "structuredContent":deliverable,"isError":false}),
        ),
        Err(error) => result(id, failure(error)),
    }
}

// formal: core — Project the service error into its public refusal family and render the fixed code, retry flag and instruction. | request_rules::deliverable_failure
pub(super) fn failure(error: DeliverableError) -> Value {
    let kind = match error {
        DeliverableError::Invalid => DeliverableFailure::Invalid,
        // Invalid file requests also include runtime permission refusals.
        DeliverableError::NotFound
        | DeliverableError::File(
            AgentFileError::NotFound
            | AgentFileError::Invalid
            | AgentFileError::NameTooLong
            | AgentFileError::RenameDisabled
            | AgentFileError::NameTaken
            | AgentFileError::RenamePermission,
        )
        | DeliverableError::Answer(AgentReadError::NotFound | AgentReadError::Forbidden)
        | DeliverableError::Document(DocumentError::NotFound) => DeliverableFailure::Inaccessible,
        DeliverableError::File(AgentFileError::TooLarge) => DeliverableFailure::TooLarge,
        DeliverableError::Changed | DeliverableError::File(AgentFileError::Conflict) => {
            DeliverableFailure::Changed
        }
        DeliverableError::File(AgentFileError::NotReady) => DeliverableFailure::NotReady,
        DeliverableError::File(AgentFileError::Unavailable) => {
            DeliverableFailure::RuntimeUnavailable
        }
        DeliverableError::File(AgentFileError::RuntimeCapacity(_))
        | DeliverableError::Answer(AgentReadError::RuntimeCapacity(_)) => DeliverableFailure::Busy,
        DeliverableError::File(AgentFileError::Unsupported) => DeliverableFailure::Unsupported,
        DeliverableError::Artifact(access)
        | DeliverableError::File(AgentFileError::Access(access))
        | DeliverableError::Answer(AgentReadError::Access(access)) => match access {
            ResourceAccessError::Store(ResourceAccessStoreError::Unavailable)
            | ResourceAccessError::Membership(MembershipError::Unavailable) => {
                DeliverableFailure::DependencyUnavailable
            }
            _ => DeliverableFailure::Inaccessible,
        },
        DeliverableError::Answer(AgentReadError::Unavailable(_))
        | DeliverableError::Document(DocumentError::Unavailable) => {
            DeliverableFailure::DependencyUnavailable
        }
        DeliverableError::Unavailable => DeliverableFailure::CapabilityUnavailable,
        DeliverableError::Answer(_) | DeliverableError::Document(_) => {
            DeliverableFailure::VerificationFailed
        }
    };
    let (code, retryable, instruction) = deliverable_failure(kind);
    json!({
        "content":[{"type":"text","text":format!(
            "This deliverable could not be verified ({code}). Retryable: {retryable}. {instruction} Do not invent a reference or claim publication."
        )}],
        "structuredContent":{"error":{"code":code,"retryable":retryable}},
        "isError":true
    })
}

// formal: no decision — Return the fixed deliverable verification tool schema and annotations.
pub(super) fn tool() -> Value {
    json!({"name":crate::request_rules::DELIVERABLE_TOOL,"title":"Verify an answer deliverable",
        "description":"After actually producing a file, verify its exact path: relative to your working directory or to the Sandbox home, or absolute under /home/cma. Or select an already published Agent artifact by its exact ID. Copy the returned marker unchanged on a standalone line in the final answer delivering that result. This reads and hashes bounded bytes; it never publishes private files, takes a snapshot, scans a directory, infers a name, or grants sharing. Do not use paths outside /home/cma or credentials. A changed live file cannot later be downloaded as its old result. Document markers come from publish_document/update_document receipts. Failures return a safe error.code and error.retryable; retryable means a delayed retry may succeed, not that the resource was verified. Follow the error's guidance and never retry indefinitely.",
        "inputSchema":{"type":"object","additionalProperties":false,"required":["kind"],"properties":{
            "kind":{"type":"string","enum":["live_file","agent_artifact"]},
            "path":{"type":"string","minLength":1,"maxLength":1024},
            "id":{"type":"string","pattern":"^art_[a-f0-9]{64}$"}
        },"oneOf":[{"required":["kind","path"],"properties":{"kind":{"const":"live_file"}}},{"required":["kind","id"],"properties":{"kind":{"const":"agent_artifact"}}}]},
        "annotations":{"readOnlyHint":true,"destructiveHint":false,"idempotentHint":true,"openWorldHint":false}})
}
