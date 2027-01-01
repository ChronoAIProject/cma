use cma_core_store::agent_capacity_recovery::settlement_quota::{
    recovery_needs_live_slot, recovery_workspace_quota_refusal,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {
    fn only_a_new_live_agent_needs_a_slot() {
        let old_live = recovery_needs_live_slot(AgentStatus::Ready, AgentStatus::Working);
        assert(!old_live);
        let leaves_live = recovery_needs_live_slot(AgentStatus::Paused, AgentStatus::Stopped);
        assert(!leaves_live);
        let recovery = recovery_needs_live_slot(AgentStatus::Failed, AgentStatus::Ready);
        assert(recovery); // checks recovery_live_slot_rule with settlement_quota_client::only_a_new_live_agent_needs_a_slot in recovery_settlement_quota::only_transition_into_live_consumes_capacity
    }

    fn counts_at_limit_refuse_and_keep_the_reported_width() {
        let spare = recovery_workspace_quota_refusal(254, 255);
        assert(spare.is_none());
        let observed = recovery_workspace_quota_refusal(300, 255);
        assert(observed == Some(255));
        let full = recovery_workspace_quota_refusal(3, 3);
        assert(full == Some(3)); // checks recovery_workspace_quota_rule with settlement_quota_client::counts_at_limit_refuse_and_keep_the_reported_width in recovery_settlement_quota::workspace_quota_refuses_at_the_inclusive_limit
    }
}
