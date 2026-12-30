use cma_core_store::agent_log_segments::writer_plan::{
    batch::stamp, preflight::PublicationBinding,
};
use vstd::prelude::*;

verus! {
    fn batch_stamp_uses_the_observed_rows_bytes_and_head() {
        let head = PublicationBinding { agent: "agt_one", incarnation: "retained", last_seq: 71 };
        let full = stamp(head, 64, 16384);
        let empty = stamp(head, 0, 0);
        let extra = stamp(head, 65, 16385);
        assert((full matches Some(s) && s.row_count == 64 && s.encoded_bytes == 16384 && s.binding.agent@ == "agt_one"@ && s.binding.incarnation@ == "retained"@ && s.binding.last_seq == 71) && (empty matches Some(s) && s.row_count == 0 && s.encoded_bytes == 0) && extra is None); // checks writer_batch_stamp_rule with batch_stamp_uses_the_observed_rows_bytes_and_head in writer_batch::batch_stamp_uses_the_observed_rows_bytes_and_head
    }
}
