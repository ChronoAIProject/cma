//! Stored tool evidence keys and source positions.

use layer2_core::sandbox::agent_output_index::AgentToolOutputState;

const MAX: u64 = 9_007_199_254_740_991;

/// Include the UTF-8 byte count so separator characters cannot alias a key.
// formal: blocked — Format the tool key using the original byte lengths. | String formatting | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_key(turn: u64, call: &str) -> String {
    format!("{turn}:{}:{call}", call.len())
}

/// Bind an output item to its original turn and captured source interval.
// formal: blocked — Observe the positions in the stored tool record. | Agent output record | agent_log_strand_c::tool_evidence_preserves_source_position_and_key
pub fn tool_valid(tool: &AgentToolOutputState, through: u64) -> bool {
    through <= MAX
        && tool.turn_sequence > 0
        && tool.start_sequence > tool.turn_sequence
        && tool.start_sequence <= through
        && tool.item_ordinal < tool.start_sequence - tool.turn_sequence
        && tool
            .output_sequence
            .is_none_or(|s| s > tool.start_sequence && s <= through)
        && tool
            .terminal_sequence
            .is_none_or(|s| s >= tool.start_sequence && s <= through)
}
