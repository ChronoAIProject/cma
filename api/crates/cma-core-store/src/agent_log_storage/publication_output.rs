//! Stored tool evidence keys and source positions.

use layer2_core::sandbox::agent_output_index::AgentToolOutputState;

use crate::{agent_log_reader_rules::tool_position_matches, agent_log_segments::MAX_SEQUENCE};

/// Include the UTF-8 byte count so separator characters cannot alias a key.
// formal: blocked — Format the tool key using the original byte lengths. | String formatting | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_key(turn: u64, call: &str) -> String {
    format!("{turn}:{}:{call}", call.len())
}

/// Bind an output item to its original turn and captured source interval.
// formal: blocked — Observe the positions in the stored tool record. | Agent output record | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_valid(tool: &AgentToolOutputState, through: u64) -> bool {
    tool_position_matches(
        tool.turn_sequence,
        tool.start_sequence,
        tool.item_ordinal,
        tool.output_sequence,
        tool.terminal_sequence,
        through,
        MAX_SEQUENCE as u64,
    )
}
