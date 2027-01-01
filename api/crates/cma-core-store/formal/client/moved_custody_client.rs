use cma_core_store::agent_observation_lease::observer::rules::moved_to_peer;
use vstd::prelude::*;

verus! {

fn only_a_live_different_owner_retires_a_requested_agent() {
    let names = vec!["asked".to_string()];
    let moved = moved_to_peer(&names, "asked", "own", Some("other"), Some(2), Some(1));
    let same = moved_to_peer(&names, "asked", "own", Some("own"), Some(2), Some(1));
    let expired = moved_to_peer(&names, "asked", "own", Some("other"), Some(1), Some(1));
    let foreign = moved_to_peer(&names, "foreign", "own", Some("other"), Some(2), Some(1));
    let unknown = moved_to_peer(&names, "asked", "own", None, Some(2), Some(1));
    proof {
        reveal_strlit("asked"); reveal_strlit("foreign"); reveal_strlit("own"); reveal_strlit("other");
        assert(names@.len() == 1);
        assert(names@[0]@ == "asked"@);
    }
    assert(moved && !same && !expired && !foreign && !unknown); // checks moved_custody_rule with moved_custody_client::only_a_live_different_owner_retires_a_requested_agent in observation_reads::a_moved_agent_leaves_its_reader
}

}
