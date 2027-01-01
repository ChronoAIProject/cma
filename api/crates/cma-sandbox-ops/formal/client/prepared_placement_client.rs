use cma_sandbox_ops::agent_worker::prepared_placement_rules::prepared_placement_matches;
use vstd::prelude::*;

verus! {

pub fn check_prepared_placement_rule() {
    let exact = prepared_placement_matches(Some(("agent", "sandbox")), "agent", "sandbox");
    let foreign_sandbox = prepared_placement_matches(Some(("agent", "other")), "agent", "sandbox");
    let foreign_agent = prepared_placement_matches(Some(("other", "sandbox")), "agent", "sandbox");
    let absent = prepared_placement_matches(None, "agent", "sandbox");
    assert(exact && !foreign_sandbox && !foreign_agent && !absent); // checks prepared_placement_rule with check_prepared_placement_rule in prepared_connection::prepared_ready_wakes_after_confirmed_ownership
}

}
