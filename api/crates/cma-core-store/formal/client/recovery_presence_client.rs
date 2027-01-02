use cma_core_store::agent_capacity_recovery::presence::rules::*;
use vstd::prelude::*;

verus! {

fn a_similar_name_is_not_the_collection() {
    let names = ["agents", "work"];
    let last = collection_listed(&names, "work");
    let similar = collection_listed(&names, "works");
    let empty = collection_listed(&[], "work");
    proof {
        reveal_strlit("agents"); reveal_strlit("work"); reveal_strlit("works");
        assert(names@[1]@ == "work"@);
        assert("works"@.len() == 5 && "work"@.len() == 4 && "agents"@.len() == 6);
    }
    assert(last && !similar && !empty); // checks recovery_collection_listed_rule with recovery_presence_client::a_similar_name_is_not_the_collection in recovery_discovery::a_collection_is_found_only_by_its_exact_name
}

}
