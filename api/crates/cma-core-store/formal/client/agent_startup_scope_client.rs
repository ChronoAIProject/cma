use cma_core_store::agent_log_segments::startup_failure::scope_answer::rules::*;
use vstd::prelude::*;

verus! {

pub fn a_look_decides_between_two_prepared_answers() {
    let held = chosen(1u8, 2u8, true);
    let ended = chosen(1u8, 2u8, false);
    assert(held == 1 && ended == 2); // checks startup_scope_choice_rule with agent_startup_scope_client::a_look_decides_between_two_prepared_answers in agent_startup_claim::an_operation_is_asked_once_and_last
}

} // verus!
