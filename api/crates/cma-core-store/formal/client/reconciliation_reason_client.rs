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

    fn stored_codes_name_their_own_reason(reason: Reason) {
        let lane = Reason::LaneRead.code();
        let agent = Reason::AgentRead.code();
        assert(lane@ == "lane_read"@ && agent@ == "agent_read"@); // checks reconciliation_code_result with reconciliation_reason_client::stored_codes_name_their_own_reason in reconciliation_reason::reconciliation_reasons_keep_their_persisted_disposition

        let runtime = Reason::StopResponseRuntimeReplaced.code();
        let turn = Reason::StopResponseTurnChanged.code();
        let source = Reason::StopResponseSourceSettled.code();
        assert(runtime@ == "stop_response_runtime_replaced"@ && turn@ == "stop_response_turn_changed"@
            && source@ == "stop_response_source_settled"@);
        let code = reason.code();
        assert(reason == Reason::InvalidEvidence ==> code@ == "invalid_evidence"@);
    }
}
