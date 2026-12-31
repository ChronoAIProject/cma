use cma_core_store::agent_log_segments::evidence_rules::{
    evidence_position_is_valid, tool_chronology_is_valid, ToolChronology,
};
use vstd::prelude::*;

verus! {
    pub fn check_tool_chronology(tool: ToolChronology, through: u64) {
        let valid = tool_chronology_is_valid(tool, through);
        assert(valid ==> 0 < tool.turn < tool.start <= through);
        let retained = ToolChronology { turn: 3, start: 4, item_ordinal: 0, output: Some(5), terminal: Some(4) };
        let expired = tool_chronology_is_valid(retained, 4);
        let accepted = tool_chronology_is_valid(retained, 5);
        let early = ToolChronology { output: Some(4), ..retained };
        let early_output = tool_chronology_is_valid(early, 5);
        assert(!expired && accepted && !early_output); // checks agent_tool_chronology with agent_log_evidence_client::check_tool_chronology in agent_log_evidence::tool_evidence_is_bounded_by_the_original_turn_and_live_head
    }

    pub fn check_evidence_head_bounds(sequence: i64, revision: i64, head: i64, head_revision: i64) {
        let valid = evidence_position_is_valid(sequence, revision, head, head_revision);
        assert(valid ==> sequence <= head && revision <= head_revision);
        let exact = evidence_position_is_valid(5, 8, 5, 8);
        let ahead = evidence_position_is_valid(5, 9, 5, 8);
        let zero = evidence_position_is_valid(0, 8, 5, 8);
        assert(exact && !ahead && !zero); // checks agent_evidence_head_bounds with agent_log_evidence_client::check_evidence_head_bounds in agent_log_evidence::stored_evidence_cannot_exceed_the_current_head_coordinate
    }
}
