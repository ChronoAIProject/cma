use cma_gateway::setup_event_flow::*;
use vstd::prelude::*;

verus! {

pub fn check_continuation_prefix(reference: &[u8]) {
    let actual = setup_continuation_reference(reference);
    let exact = setup_continuation_reference(b"cma1.cont.");
    let suffixed = setup_continuation_reference(b"cma1.cont.grant.id");
    let missing_dot = setup_continuation_reference(b"cma1.cont");
    let misplaced = setup_continuation_reference(b"xcma1.cont.");
    let lower = setup_continuation_reference(b"cma1.Cont.");
    let ghost prefix = seq![99u8, 109u8, 97u8, 49u8, 46u8, 99u8, 111u8, 110u8, 116u8, 46u8];
    let ghost expected = reference@.len() >= 10 && reference@.subrange(0, 10) =~= prefix;
    assert(actual == expected && exact && suffixed && !missing_dot && !misplaced && !lower); // checks setup_continuation_reference_rule with setup_event_flow_cases::check_continuation_prefix in bot_setup::bot_setup_continuation_prefix_is_exact
}

pub fn check_continuation_binding(linked: &str, requested: &str, configured: &str) {
    let actual = continuation_binding_matches(linked, requested, configured);
    let exact = continuation_binding_matches("first", "first", "first");
    let stale = continuation_binding_matches("other", "first", "first");
    let foreign = continuation_binding_matches("first", "first", "other");
    assert(actual == (linked@ == requested@ && requested@ == configured@) && exact && !stale && !foreign); // checks continuation_binding_rule with setup_event_flow_cases::check_continuation_binding in bot_setup::bot_setup_continuation_requires_exact_binding
}

pub fn check_continuation_route(current: ContinuationRoute, retained: ContinuationRoute) {
    let actual = continuation_route_matches(current, retained);
    let route = ContinuationRoute { generation: 4, agent: "a", worktree: "w", conversation: "c" };
    let accepted = continuation_route_matches(route, route);
    let generation = continuation_route_matches(ContinuationRoute { generation: 3, ..route }, route);
    let agent = continuation_route_matches(ContinuationRoute { agent: "b", ..route }, route);
    let worktree = continuation_route_matches(ContinuationRoute { worktree: "x", ..route }, route);
    let conversation = continuation_route_matches(ContinuationRoute { conversation: "d", ..route }, route);
    let ghost equal = current.generation == retained.generation && current.agent@ == retained.agent@
        && current.worktree@ == retained.worktree@ && current.conversation@ == retained.conversation@;
    assert(actual == equal && accepted && !generation && !agent && !worktree && !conversation); // checks continuation_route_rule with setup_event_flow_cases::check_continuation_route in bot_setup::bot_setup_continuation_preserves_original_event_and_route
}

}
