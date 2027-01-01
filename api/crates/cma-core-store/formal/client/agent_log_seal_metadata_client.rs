use cma_core_store::agent_log_segments::reads::metadata::seals::{
    containing_neighbors, seal_matches, SealScope,
};
use vstd::prelude::*;

verus! {

fn scope(ordinal: i64) -> (result: SealScope<'static>)
    ensures result.agent@ == "agent"@, result.incarnation@ == "incarnation"@, result.ordinal == ordinal,
{
    SealScope { agent: "agent", incarnation: "incarnation", ordinal }
}

fn point_read_keeps_the_exact_seal_address() {
    proof {
        reveal_strlit("incarnation");
        reveal_strlit("foreign");
    }
    let exact = seal_matches(scope(0), scope(0));
    let wrong_position = seal_matches(scope(0), scope(1));
    let wrong_incarnation = seal_matches(scope(0), SealScope { agent: "agent", incarnation: "foreign", ordinal: 0 });
    assert(exact && !wrong_position && !wrong_incarnation); // checks seal_metadata_point_rule with point_read_keeps_the_exact_seal_address in agent_log_seal_metadata::seal_points_require_the_exact_decoded_address
}

fn containing_seal_keeps_its_immediate_neighbors_and_bounds() {
    let interior = containing_neighbors(scope(3), scope(1), 3, 4, 4);
    let adjacent = containing_neighbors(scope(2), scope(1), 3, 4, 3);
    let first = containing_neighbors(scope(1), scope(0), 1, 2, 1);
    let outside = containing_neighbors(scope(3), scope(1), 3, 4, 5);
    let active = containing_neighbors(scope(1), scope(1), 3, 4, 3);
    assert((interior matches Some(n) && n.previous == Some(0) && n.next_seal == Some(2)) // checks seal_metadata_containing_rule with containing_seal_keeps_its_immediate_neighbors_and_bounds in agent_log_seal_metadata::containing_seal_checks_predecessor_before_successor
        && (adjacent matches Some(n) && n.previous == Some(0) && n.next_seal is None)
        && (first matches Some(n) && n.previous is None && n.next_seal is None)
        && outside is None && active is None);
}

}
