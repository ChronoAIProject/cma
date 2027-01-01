use cma_core_store::agent_observation_lease::observer::rules::snapshot_answers_agent;
use vstd::prelude::*;

verus! {

fn a_successful_answer_names_the_requested_agent() {
    let own = snapshot_answers_agent("agt_a", Ok(Some("agt_a")));
    let swapped = snapshot_answers_agent("agt_a", Ok(Some("agt_b")));
    let absent = snapshot_answers_agent("agt_a", Ok(None));
    let refused = snapshot_answers_agent("agt_a", Err(()));
    proof { reveal_strlit("agt_a"); reveal_strlit("agt_b"); }
    assert(own && !swapped && !absent && refused); // checks reading_snapshot_agent_rule with observation_pairing_client::a_successful_answer_names_the_requested_agent in observation_reads::only_answers_for_the_requested_agents_are_paired
}

}
