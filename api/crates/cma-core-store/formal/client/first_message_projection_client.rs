use cma_core_store::trigger_first_messages::projection::rules::*;
use cma_sandbox_domain::first_message_shape::FirstMessageDelivery;
use vstd::prelude::*;

verus! {

fn a_dispatched_message_is_not_closed_here() {
    let refused = closes_message(true, false, true);
    let running = closes_message(false, false, true);
    let dispatched = closes_message(true, true, true);
    let later = closes_message(true, false, false);
    assert(refused && !running && !dispatched && !later); // checks undispatched_message_rule with first_message_projection_client::a_dispatched_message_is_not_closed_here in trigger_first_message_projection::a_command_that_never_ran_closes_its_message
}

fn a_message_with_evidence_is_not_closed_here() {
    use FirstMessageDelivery::*;
    let queued = waits_for_dispatch(Queued);
    let fenced = waits_for_dispatch(DispatchFenced);
    let written = waits_for_dispatch(WriteConfirmed);
    let observed = waits_for_dispatch(ExecutionObserved);
    let completed = waits_for_dispatch(Completed);
    let failed = waits_for_dispatch(Failed);
    let recovering = waits_for_dispatch(RecoveryRequired);
    assert(queued && !fenced && !written && !observed && !completed && !failed && !recovering); // checks undispatched_state_rule with first_message_projection_client::a_message_with_evidence_is_not_closed_here in trigger_first_message_projection::only_a_queued_message_is_closed
}

} // verus!
