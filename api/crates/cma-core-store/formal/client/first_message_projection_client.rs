use cma_core_store::trigger_first_messages::projection::rules::*;
use vstd::prelude::*;

verus! {

fn a_dispatched_message_is_not_closed_here() {
    let refused = closes_message(true, false, true);
    let running = closes_message(false, false, true);
    let dispatched = closes_message(true, true, true);
    let later = closes_message(true, false, false);
    assert(refused && !running && !dispatched && !later); // checks undispatched_message_rule with first_message_projection_client::a_dispatched_message_is_not_closed_here in trigger_first_message_projection::a_command_that_never_ran_closes_its_message
}

} // verus!
