use cma_core_store::operation_rules::agent_journal_rules::agent_journal_observation;
use vstd::prelude::*;

verus! {

fn journal_keeps_positions_and_distinguishes_unreadable_arrays() {
    let model = [true, false, true, false];
    let retained = [false, true, false, true, false, true];
    let observed = agent_journal_observation(model, retained, Ok([Err(3u8), Ok(2usize)]));
    let unreadable = agent_journal_observation(model, retained, Err(4u8));
    let empty = agent_journal_observation(model, retained, Ok([Ok(0usize), Err(5u8)]));
    assert(observed.0@ =~= seq![true, false, true, false, false, true, false, true, false, true]);
    assert(unreadable.1@[0] is None && unreadable.1@[1] is None);
    assert(empty.1@[0] == Some(0) && empty.1@[1] is None);
    assert(observed.1@[0] is None && observed.1@[1] == Some(2)); // checks agent_journal_observation_result with agent_journal_client::journal_keeps_positions_and_distinguishes_unreadable_arrays in agent_journal::projects_each_marker_and_each_array_independently
}

}
