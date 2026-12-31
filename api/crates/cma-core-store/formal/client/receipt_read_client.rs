use cma_core_store::agent_capacity_recovery::{
    receipt_read::{recovery_receipt_event, recovery_receipt_step},
    result_rules::ResultPhase,
};
use vstd::prelude::*;

verus! {
    fn original_or_exact_step() {
        let original = recovery_receipt_step(1);
        assert(original.is_none());
        let second = recovery_receipt_step(2);
        assert(second == Some(2)); // checks recovery_receipt_step_rule with receipt_read_client::original_or_exact_step in recovery_receipt_read::admission_uses_original_and_other_revisions_use_exact_step
    }

    fn completed_event_uses_original_sequence() {
        let admitted = recovery_receipt_event(ResultPhase::Admitted, 40);
        let attaching = recovery_receipt_event(ResultPhase::Attaching, 40);
        let superseded = recovery_receipt_event(ResultPhase::Superseded, 40);
        assert(admitted.is_none() && attaching.is_none() && superseded.is_none());
        let retained = recovery_receipt_event(ResultPhase::Completed, 40);
        assert(retained == Some(40)); // checks recovery_receipt_event_rule with receipt_read_client::completed_event_uses_original_sequence in recovery_receipt_read::completed_work_reads_only_its_retained_sequence
    }
}
