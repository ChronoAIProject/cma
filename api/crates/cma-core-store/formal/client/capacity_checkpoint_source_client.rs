use cma_core_store::agent_capacity_recovery::checkpoint_source::{
    recovery_checkpoint_proved, recovery_checkpoint_required, recovery_checkpoint_turn_precedes,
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

fn a_checkpoint_needs_its_anchor_its_agent_and_an_earlier_turn() {
    let all = recovery_checkpoint_proved(true, || -> (r: bool) ensures r { true }, 8, 9);
    let anchor = recovery_checkpoint_proved(false, || -> (r: bool) ensures r { true }, 8, 9);
    let agent = recovery_checkpoint_proved(true, || -> (r: bool) ensures !r { false }, 8, 9);
    let turn = recovery_checkpoint_proved(true, || -> (r: bool) ensures r { true }, 9, 9);
    assert(all && !anchor && !agent && !turn); // checks recovery_checkpoint_proved_rule with capacity_checkpoint_source_client::a_checkpoint_needs_its_anchor_its_agent_and_an_earlier_turn in recovery_checkpoint_source::a_checkpoint_needs_its_anchor_its_agent_and_an_earlier_turn
    let own = || -> (r: bool) ensures r { true };
    assert(cma_core_store::agent_capacity_recovery::checkpoint_source::single_agent_answer(own));
    let loose = || -> (r: bool) ensures r || !r { true };
    assert(!cma_core_store::agent_capacity_recovery::checkpoint_source::single_agent_answer(loose));
    let unasked = recovery_checkpoint_proved(false, loose, 8, 9);
    assert(!unasked);
}

/// The same checkpoint has one answer.
proof fn a_checkpoint_has_one_answer<F: FnOnce() -> bool>(
    recorded: bool, matches_agent: F, turn: u64, first_append: u64, one: bool, other: bool,
)
    requires
        recorded ==> cma_core_store::agent_capacity_recovery::checkpoint_source::single_agent_answer(matches_agent),
        cma_core_store::agent_capacity_recovery::checkpoint_source::recovery_checkpoint_proved_rule(recorded, matches_agent, turn, first_append, one),
        cma_core_store::agent_capacity_recovery::checkpoint_source::recovery_checkpoint_proved_rule(recorded, matches_agent, turn, first_append, other),
    ensures
        one == other,
{
}

}
