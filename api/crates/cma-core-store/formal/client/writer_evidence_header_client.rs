use cma_core_store::agent_log_segments::evidence::header::{
    record_allowed, seek_fields_allowed, EvidenceHeader, EvidenceIdentity, SeekField,
};
use vstd::prelude::*;

verus! {
    fn evidence_seek_fields_require_both_exact_int64s() {
        let indexed = seek_fields_allowed("output_change", SeekField::Int64, SeekField::Int64);
        let wrong_width = seek_fields_allowed("output_change", SeekField::Int64, SeekField::Other);
        let unindexed = seek_fields_allowed("operation", SeekField::Absent, SeekField::Absent);
        let surplus = seek_fields_allowed("operation", SeekField::Absent, SeekField::Other);
        assert(indexed && !wrong_width && unindexed && !surplus); // checks writer_evidence_wire_header_rule with evidence_seek_fields_require_both_exact_int64s in writer_evidence_header::evidence_seek_fields_require_both_exact_int64s
    }

    fn evidence_reader_matches_the_exact_stored_header(row_id: &str) {
        let expected = EvidenceIdentity {
            row_id: "retained", agent: "agt_one", incarnation: "i1", generation: "g1",
            kind: "operation", key: "3",
        };
        let stored = EvidenceHeader {
            identity: EvidenceIdentity { row_id, agent: "agt_one", incarnation: "i1",
                generation: "g1", kind: "operation", key: "3" },
            format: 1, through: 20, revision: 4,
        };
        let allowed = record_allowed(stored, expected, (20, 4));
        assert(allowed == (row_id@ == "retained"@)); // checks writer_evidence_record_header_rule with evidence_reader_matches_the_exact_stored_header in writer_evidence_header::evidence_reader_matches_the_exact_stored_header
    }
}
