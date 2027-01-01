use cma_core_store::agent_log_segments::writer_plan::encoding::{encoded_total, row_matches};
use vstd::prelude::*;

verus! {
    fn identity_binds_the_agent_position_and_created_tag() {
        proof {
            reveal_strlit("agent-a");
            reveal_strlit("agent-b");
        }
        let created = row_matches("agent-a", "agent-a", 0, 0, 1, true);
        let next = row_matches("agent-a", "agent-a", 8, 2, 11, false);
        let foreign = row_matches("agent-a", "agent-b", 8, 2, 11, false);
        let wrong_position = row_matches("agent-a", "agent-a", 8, 2, 10, false);
        let missing_created = row_matches("agent-a", "agent-a", 0, 0, 1, false);
        let extra_created = row_matches("agent-a", "agent-a", 1, 0, 2, true);
        let last = row_matches("agent-a", "agent-a", 9_007_199_254_740_990, 0, 9_007_199_254_740_991, false);
        let overflow = row_matches("agent-a", "agent-a", 9_007_199_254_740_991, 0, 9_007_199_254_740_992, false);
        let last_slot = row_matches("agent-a", "agent-a", 1, 63, 65, false);
        let outside_batch = row_matches("agent-a", "agent-a", 1, 64, 66, false);
        assert(created && next && !foreign && !wrong_position && !missing_created && !extra_created && last && !overflow && last_slot && !outside_batch); // checks writer_row_identity with identity_binds_the_agent_position_and_created_tag in writer_encoding::identity_binds_the_agent_position_and_created_tag
    }

    fn bson_accounting_keeps_exact_document_and_segment_limits() {
        let document_limit = encoded_total(0, 16_777_216);
        let large_document = encoded_total(0, 16_777_217);
        let segment_limit = encoded_total(69_206_015, 1);
        let large_segment = encoded_total(69_206_016, 1);
        let overflow = encoded_total(i64::MAX, 1);
        assert(document_limit == Some(16_777_216) && large_document is None && segment_limit == Some(69_206_016) && large_segment is None && overflow is None); // checks writer_encoded_total with bson_accounting_keeps_exact_document_and_segment_limits in writer_encoding::bson_accounting_keeps_exact_document_and_segment_limits
    }
}
