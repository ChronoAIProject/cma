use cma_core_store::agent_capacity_recovery::{
    receipt_read::{recovery_publication_row, recovery_receipt_event, recovery_receipt_request_matches, recovery_receipt_step, ReceiptReadFailure, ReceiptRequest},
    result_rules::{RecoveryIdentity, ResultPhase},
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

    fn readback_preserves_request_time() {
        proof { reveal_strlit("before"); reveal_strlit("later"); }
        let request = ReceiptRequest {
            identity: RecoveryIdentity { agent: "agent", key: "creation", fingerprint: "original" },
            failure_sequence: 40,
            requested_at: "before",
        };
        let original = recovery_receipt_request_matches(request, request);
        assert(original);
        let changed = ReceiptRequest { requested_at: "later", ..request };
        let mismatched = recovery_receipt_request_matches(changed, request);
        assert(!mismatched); // checks recovery_receipt_request_rule with receipt_read_client::readback_preserves_request_time in recovery_receipt_read::readback_requires_the_entire_original_request
    }

    fn original_publication_observation_selects_only_found_rows() {
        let absent = recovery_publication_row::<u64, u64>(Ok(None));
        let driver = recovery_publication_row::<u64, u64>(Err(17));
        assert(absent matches Err(ReceiptReadFailure::Unresolved));
        assert(driver matches Err(ReceiptReadFailure::Driver(error)) && error == 17);
        let found = recovery_publication_row::<u64, u64>(Ok(Some(41)));
        assert(found == Ok(41)); // checks recovery_publication_observation_rule with receipt_read_client::original_publication_observation_selects_only_found_rows in recovery_receipt_read::publication_absence_remains_unresolved
    }
}
