use cma_core_store::agent_commands::reconciliation_reason::Reason;
use vstd::prelude::*;

verus! {
    fn target_loss_keeps_the_three_stored_reasons(reason: Reason) {
        let lost = Reason::StopResponseSourceSettled.stop_response_target_loss();
        assert(lost);
        let structural = Reason::InvalidEvidence.stop_response_target_loss();
        assert(!structural); // checks reconciliation_target_loss_result with reconciliation_reason_client::target_loss_keeps_the_three_stored_reasons in reconciliation_reason::reconciliation_reasons_keep_their_persisted_disposition

        let actual = reason.stop_response_target_loss();
        assert(actual == (reason == Reason::StopResponseRuntimeReplaced
            || reason == Reason::StopResponseTurnChanged
            || reason == Reason::StopResponseSourceSettled));
    }

    fn permanent_parking_keeps_structural_and_target_loss_reasons(reason: Reason) {
        let invalid = Reason::InvalidEvidence.parked();
        assert(invalid);
        let retry = Reason::MissingEvidence.parked();
        assert(!retry); // checks reconciliation_parked_result with reconciliation_reason_client::permanent_parking_keeps_structural_and_target_loss_reasons in reconciliation_reason::reconciliation_reasons_keep_their_persisted_disposition

        let actual = reason.parked();
        assert(actual == (reason == Reason::InvalidLane || reason == Reason::InvalidFold
            || reason == Reason::InvalidEvidence || reason == Reason::StopResponseRuntimeReplaced
            || reason == Reason::StopResponseTurnChanged || reason == Reason::StopResponseSourceSettled));
    }
}
