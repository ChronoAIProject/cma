use cma_core_store::agent_log_segments::evidence::output_row::{output_row_verdict, OutputRow, OutputRowVerdict};
use vstd::prelude::*;

verus! {
    fn output_row(valid: bool) {
        proof! {
            reveal_strlit("output_change"); reveal_strlit("tool_output"); reveal_strlit("turn_output");
            reveal_strlit("2:0"); reveal_strlit("2"); reveal_strlit("a"); reveal_strlit("b");
        }
        let change = OutputRow::Change { valid: true, turn: 2, ordinal: 0, source: 3, key: "2:0" };
        let checked = output_row_verdict(change, 3, ("output_change", "2:0"), (Some(2), Some(0)));
        let unsought = output_row_verdict(change, 3, ("output_change", "2:0"), (None, None));
        let shifted = output_row_verdict(change, 3, ("output_change", "2:0"), (Some(2), Some(1)));
        let later = output_row_verdict(change, 2, ("output_change", "2:0"), (Some(2), Some(0)));
        let renamed = output_row_verdict(change, 3, ("tool_output", "2:0"), (Some(2), Some(0)));
        let foreign = output_row_verdict(OutputRow::Index { valid, agent: ("a", "b"), last: 3, key: "2" }, 3, ("turn_output", "2"), (None, None));
        let sought = output_row_verdict(OutputRow::Tool { valid, key: "2" }, 3, ("tool_output", "2"), (Some(2), None));
        let other = output_row_verdict(OutputRow::Other, 3, ("queued", "2"), (None, None));
        assert(checked is Checked && unsought is Refused && shifted is Refused && later is Refused && renamed is Refused && foreign is Refused && sought is Refused && other is NoOutput); // checks output_evidence_row_rule with writer_evidence_output_row_client::output_row in writer_evidence_record::an_output_row_needs_its_check_key_and_seek_fields
    }
}
