use super::interaction_admission::AgentCommandEnvelope;
use super::AgentCommand;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("admission_metadata_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ResponseMetadata<'a, Metadata> {
    Continuation([(&'static str, &'a str); 5]),
    Message(&'a Metadata),
    Empty,
}

// Rule — A retained continuation supplies exactly its five provenance fields before any ordinary message metadata is used.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures response_metadata_rule(envelope, result)))]
pub fn response_metadata_plan<C, M, P>(
    envelope: &AgentCommandEnvelope<C, M, P>,
) -> ResponseMetadata<'_, M> {
    if let Some(continuation) = &envelope.continuation {
        ResponseMetadata::Continuation([
            (
                "cma_parent_command_id",
                continuation.parent_command_id.as_str(),
            ),
            (
                "cma_parent_response_id",
                continuation.parent_response_id.as_str(),
            ),
            (
                "cma_parent_fingerprint",
                continuation.parent_fingerprint.as_str(),
            ),
            ("cma_artifact_id", continuation.artifact_id.as_str()),
            (
                "cma_command_fingerprint",
                envelope.request_fingerprint.as_str(),
            ),
        ])
    } else if let AgentCommand::Message { metadata, .. } = &envelope.command {
        ResponseMetadata::Message(metadata)
    } else {
        ResponseMetadata::Empty
    }
}
