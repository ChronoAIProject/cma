use cma_core_store::agent_capacity_recovery::{
    current_result::ResultPosition,
    receipt_binding::{recovery_receipt_lineage_matches, recovery_receipt_source_matches},
    result_rules::RecoveryPublication,
};
use vstd::prelude::*;

verus! {
    fn exact_receipt_source() {
        proof { reveal_strlit("recovery"); reveal_strlit("recovery:step:2"); reveal_strlit("incarnation"); reveal_strlit("foreign"); }
        let exact = recovery_receipt_source_matches("incarnation", "recovery:step:2", "incarnation", "recovery:step:2");
        assert(exact);
        let foreign = recovery_receipt_source_matches("foreign", "recovery:step:2", "incarnation", "recovery:step:2");
        assert(!foreign);
        let initial = recovery_receipt_source_matches("incarnation", "recovery", "incarnation", "recovery:step:2");
        assert(!initial); // checks recovery_receipt_source_rule with receipt_binding_client::exact_receipt_source in recovery_receipt_binding::source_requires_the_original_incarnation_and_step
    }

    fn admission_receipt_records_no_events() {
        let admitted = RecoveryPublication {
            expected_revision: 11, result_revision: 12, expected_seq: 40, last_seq: 40,
            appended_at: "accepted",
        };
        let latest = RecoveryPublication {
            expected_revision: 12, result_revision: 13, expected_seq: 40, last_seq: 41,
            appended_at: "completed",
        };
        let retained = ResultPosition { revision: 13, sequence: 41 };
        let current = ResultPosition { revision: 13, sequence: 42 };
        let valid = recovery_receipt_lineage_matches(admitted, latest, 40, retained, current);
        assert(valid);
        let appended = RecoveryPublication { expected_seq: 39, ..admitted };
        let changed = recovery_receipt_lineage_matches(appended, latest, 40, retained, current);
        assert(!changed); // checks recovery_receipt_lineage_rule with receipt_binding_client::admission_receipt_records_no_events in recovery_receipt_binding::admission_and_latest_receipts_bind_the_recovery_position
    }
}
