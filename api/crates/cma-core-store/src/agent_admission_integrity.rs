//! Build creation metadata from the already validated immutable creation receipt.
use crate::{
    agent_log_segments::writer_plan::AppendCapacity,
    agent_log_storage::legacy_append::{empty_summary, prepare_append, PreparedAppend},
};
use layer2_core::sandbox::{
    store::{AgentCreation, SandboxStoreError},
    AgentLogCheckpoint,
};

// formal: no decision — Append the one creation entry to the empty log within the ordinary budget.
pub fn initial_integrity(creation: &AgentCreation) -> Result<PreparedAppend, SandboxStoreError> {
    let entries = std::slice::from_ref(&creation.initial_log);
    let semantic = AgentLogCheckpoint::empty().after_append(entries, &creation.agent)?;
    prepare_append(
        &creation.agent,
        &empty_summary(),
        entries,
        creation.agent.revision,
        semantic,
        AppendCapacity::Normal,
    )
}
