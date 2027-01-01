use cma_core_store::agent_log_segments::evidence::acceptance::{record_accepted, RecordCheck};
use vstd::prelude::*;

verus! {
    fn acceptance(valid: bool) {
        proof! { reveal_strlit("turn"); reveal_strlit("queued"); reveal_strlit("7"); reveal_strlit("8"); }
        let exact = record_accepted(RecordCheck::Retained { valid: true, stored: ("turn", "7"), expected: ("turn", "7") });
        assert(exact); // checks writer_evidence_acceptance_rule with writer_evidence_acceptance_client::acceptance in writer_evidence_record::a_record_needs_its_own_check_and_exact_seek_fields
        let kind = record_accepted(RecordCheck::Retained { valid, stored: ("queued", "7"), expected: ("turn", "7") });
        let key = record_accepted(RecordCheck::Retained { valid, stored: ("turn", "8"), expected: ("turn", "7") });
        let invalid = record_accepted(RecordCheck::Retained { valid: false, stored: ("turn", "7"), expected: ("turn", "7") });
        assert(!kind && !key && !invalid);
        let output = record_accepted(RecordCheck::Output { valid: true });
        let refused = record_accepted(RecordCheck::Output { valid: false });
        let unchecked = record_accepted(RecordCheck::UncheckedOutput);
        assert(output && !refused && !unchecked);
    }
}
