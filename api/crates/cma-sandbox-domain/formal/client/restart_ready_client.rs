use cma_sandbox_domain::lease::{lease_facts, ActiveOpLease};
use cma_sandbox_domain::sandbox::store::agent_restart_guard::{owner_restart_guard, RestartReceipt, RestartState};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

pub fn check_exact_lease(left: &ActiveOpLease, right: &ActiveOpLease) {
    let equal = left.same_retained_custody(right);
    assert(equal == (lease_facts(left) == lease_facts(right))); // checks exact_lease_equality_rule with restart_ready_client::check_exact_lease in restart_ready::restart_checks_exact_custody_and_response
    let same = left.same_retained_custody(left);
    assert(same);
}

pub fn check_restart_guard(
    state: RestartState<'_>, lease: &ActiveOpLease, receipt: RestartReceipt<'_>,
    expected: &str, at: &str,
)
    requires state.conversation_id is Some,
{
    let ghost retained = state.conversation_id;
    let ghost received = receipt.conversation_id;
    let ghost fence = receipt.fence;
    let ghost status = state.status;
    let ready = owner_restart_guard(state, lease, receipt, expected, at);
    assert(ready ==> retained->0@ == received@);
    assert(ready ==> fence == lease_facts(lease).2 && status is Restarting);
}

pub fn check_absent_restart_conversation(lease: &ActiveOpLease, expected: &str, at: &str) {
    let custody = lease.observe();
    let absent = owner_restart_guard(
        RestartState {
            status: AgentStatus::Restarting, held_lease: Some(lease), fence: custody.fence,
            agent_id: "agent", conversation_id: None, runtime_generation: Some(4), active_turn: None,
            stop_requested: false, updated_at: at,
        }, lease,
        RestartReceipt { fence: custody.fence, effect_key: expected, agent_id: "agent", conversation_id: "conversation" },
        expected, at,
    );
    assert(!absent); // checks restart_ready_guard_rule with restart_ready_client::check_absent_restart_conversation in restart_ready::restart_checks_exact_custody_and_response
}

}
