use cma_core_store::agent_capacity_recovery::source::rules::segment_route_evidence;
use vstd::prelude::*;

verus! {

fn only_the_asked_sandbox_can_require_segments() {
    let format = segment_route_evidence("a", Some("a"), true, true);
    let newer = segment_route_evidence("a", Some("a"), false, false);
    let earlier = segment_route_evidence("a", Some("a"), false, true);
    let other = segment_route_evidence("a", Some("b"), true, false);
    proof { reveal_strlit("a"); reveal_strlit("b"); }
    assert(format && newer && !earlier && !other); // checks segment_route_predicate with segment_route_evidence_client::only_the_asked_sandbox_can_require_segments in recovery_source::a_sandbox_with_one_segmented_agent_uses_segments
}

}
