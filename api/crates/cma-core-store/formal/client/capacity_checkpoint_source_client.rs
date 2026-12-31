use cma_core_store::agent_capacity_recovery::checkpoint_source::{
    recovery_checkpoint_required, recovery_checkpoint_turn_precedes,
};
use cma_sandbox_domain::status::AgentStatus;
use vstd::prelude::*;

verus! {

fn only_failed_status_requires_checkpoint() {
    let failed = recovery_checkpoint_required(Some(AgentStatus::Failed));
    let another_status = recovery_checkpoint_required(Some(AgentStatus::Restarting));
    let other_event = recovery_checkpoint_required(None);
    assert(failed && !another_status && !other_event); // checks recovery_checkpoint_source_rule with capacity_checkpoint_source_client::only_failed_status_requires_checkpoint in recovery_checkpoint_source::checkpoint_is_required_only_for_a_failed_status_change
}

fn turn_must_be_positive_and_earlier() {
    let missing = recovery_checkpoint_turn_precedes(0, 9);
    let earlier = recovery_checkpoint_turn_precedes(8, 9);
    let equal = recovery_checkpoint_turn_precedes(9, 9);
    let later = recovery_checkpoint_turn_precedes(10, 9);
    assert(!missing && earlier && !equal && !later); // checks recovery_checkpoint_turn_rule with capacity_checkpoint_source_client::turn_must_be_positive_and_earlier in recovery_checkpoint_source::checkpoint_predecessor_requires_a_positive_earlier_turn
}

}
