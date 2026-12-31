use cma_core_store::agent_control_transaction::publication::rules::*;
use vstd::prelude::*;

verus! {

fn only_an_entry_appends_to_the_log() {
    let none = legacy_step(0);
    let one = legacy_step(1);
    let many = legacy_step(usize::MAX);
    assert(none is Carry && one is Append && many is Append); // checks legacy_step_rule with control_publication_client::only_an_entry_appends_to_the_log in control_publication::a_control_without_an_entry_carries_its_proof
}

fn a_turn_is_not_ended_behind_an_unproved_log() {
    let missing = proved_history(None);
    let invalid = proved_history(Some(false));
    let valid = proved_history(Some(true));
    assert(valid && !invalid && !missing); // checks proved_history_rule with control_publication_client::a_turn_is_not_ended_behind_an_unproved_log in control_publication::a_turn_is_not_ended_behind_an_unproved_log
}

}
