//! Adapt S4's certified response interval without deriving facts in a reader.
use layer2_core::sandbox::{
    store::{indexed::AgentOutputTurn, SandboxStoreError},
    AgentLogTurnFacts,
};

use super::rules::output_metadata;

// formal: core — Copy the verified plain metadata fields into the indexed turn. | segment_indexed_turn::rules::output_metadata
pub(super) fn convert(
    facts: AgentLogTurnFacts,
    corrupt: fn() -> SandboxStoreError,
) -> Result<AgentOutputTurn, SandboxStoreError> {
    let fields = output_metadata(
        facts.response_usage.is_some(),
        facts.legacy_model_known,
        facts.response_usage_sequence,
        facts.end_sequence,
        facts.prewrite_failure_sequence,
    )
    .ok_or_else(corrupt)?;
    Ok(AgentOutputTurn {
        legacy_model_known: fields.legacy_model_known,
        usage_sequence: fields.usage_sequence,
        terminal_sequence: fields.terminal_sequence,
        prewrite_sequence: fields.prewrite_sequence,
        facts,
    })
}
