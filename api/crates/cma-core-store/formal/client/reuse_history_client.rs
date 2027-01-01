use cma_core_store::agent_admission::reuse_history::rules::*;
use vstd::prelude::*;

verus! {

fn one_owner_message_anywhere_is_input() {
    let empty: [bool; 0] = [];
    let quiet = [false, false, false];
    let last = [false, false, true];
    let nothing = owner_wrote(&empty);
    let silent = owner_wrote(&quiet);
    let wrote = owner_wrote(&last);
    proof {
        assert(last@[2]);
    }
    assert(!nothing && !silent && wrote); // checks reuse_owner_input_rule with reuse_history_client::one_owner_message_anywhere_is_input in agent_reuse_history::an_owner_message_anywhere_in_the_log_is_input
}

fn only_new_entries_replace_the_agent() {
    let none = legacy_reuse(0);
    let one = legacy_reuse(1);
    assert(none is Prove && one is Append); // checks reuse_legacy_write_rule with reuse_history_client::only_new_entries_replace_the_agent in agent_reuse_history::a_reuse_is_published_only_on_the_read_agent
}

} // verus!
