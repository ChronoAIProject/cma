use cma_core_store::agent_operation::rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_revive_admission() {
        let live = LiveRevive {
            is_revive: true, is_executing: true, fence: 7, operation: "incumbent",
        };
        let reuse = revive_admission(true, true, 7, Some(live), "incumbent", None);
        let new = revive_admission(true, true, 7, Some(live), "successor", Some("incumbent"));
        let foreign = revive_admission(true, true, 7, Some(live), "successor", Some("other"));
        let premature = revive_admission(true, false, 7, None, "successor", None);
        let wrong_fence = revive_admission(true, true, 8, Some(live), "incumbent", None);
        let last = revive_admission(true, true, i64::MAX as u64 - 1, None, "successor", None);
        let exhausted = revive_admission(true, true, i64::MAX as u64, None, "successor", None);
        assert(reuse == Some(ReviveAdmission::Reuse) && new == Some(ReviveAdmission::Install(8)) && foreign.is_none() && premature.is_none() && wrong_fence.is_none() && last == Some(ReviveAdmission::Install(i64::MAX as u64)) && exhausted.is_none()); // checks exact_revive_admission with agent_operation_client::check_revive_admission in agent_operation::revive_reuses_only_the_exact_child_custody
    }

    pub fn check_admission_time() {
        let admitted = admitted_at(481_000, 480_000);
        let underflow = admitted_at(i64::MIN, 1);
        assert(admitted == Some(1_000) && underflow.is_none()); // checks exact_admission_time with agent_operation_client::check_admission_time in agent_operation::revive_reuses_only_the_exact_child_custody
    }

    pub fn check_positive_fence() {
        let present = positive_operation_fence(Some(7));
        let zero = positive_operation_fence(Some(0));
        let negative = positive_operation_fence(Some(-1));
        let missing = positive_operation_fence(None);
        assert(present == Some(7) && zero.is_none() && negative.is_none() && missing.is_none()); // checks exact_positive_fence with agent_operation_client::check_positive_fence in agent_operation::stored_operation_distinguishes_fence_retention_and_live_custody
    }

    pub fn check_payload_shape() {
        let only_fence = lease_payload_required(1);
        let whole_lease = lease_payload_required(2);
        assert(!only_fence && whole_lease); // checks operation_payload_required with agent_operation_client::check_payload_shape in agent_operation::stored_operation_distinguishes_fence_retention_and_live_custody
    }

    pub fn check_settlement_identity() {
        let exact = attach_operation_lease(Some("lease"), Some(7), "lease", 7);
        let wrong_id = attach_operation_lease(Some("other"), Some(7), "lease", 7);
        let wrong_fence = attach_operation_lease(Some("lease"), Some(6), "lease", 7);
        assert(!exact && wrong_id && wrong_fence); // checks attach_unsettled_operation with agent_operation_client::check_settlement_identity in agent_operation::stored_operation_distinguishes_fence_retention_and_live_custody
    }

    pub fn check_pending_projection() {
        let transition = pending_agent_work(AgentWork::Transitioning, true);
        let ready = pending_agent_work(AgentWork::Ready, true);
        let idle = pending_agent_work(AgentWork::Ready, false);
        let other = pending_agent_work(AgentWork::Other, true);
        assert(transition && ready && !idle && !other); // checks exact_pending_agent_work with agent_operation_client::check_pending_projection in agent_operation::pending_work_uses_agent_status_and_skill_origin
    }
}
