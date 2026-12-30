use cma_gateway::setup_event_flow::*;
use vstd::prelude::*;

verus! {

pub fn check_continuation_prefix(reference: &[u8]) {
    let actual = setup_continuation_reference(reference);
    let exact_bytes: &[u8] = &[99, 109, 97, 49, 46, 99, 111, 110, 116, 46];
    let suffixed_bytes: &[u8] = &[99, 109, 97, 49, 46, 99, 111, 110, 116, 46, 120];
    let missing_dot_bytes: &[u8] = &[99, 109, 97, 49, 46, 99, 111, 110, 116];
    let misplaced_bytes: &[u8] = &[120, 99, 109, 97, 49, 46, 99, 111, 110, 116, 46];
    let wrong_case_bytes: &[u8] = &[99, 109, 97, 49, 46, 67, 111, 110, 116, 46];
    let exact = setup_continuation_reference(exact_bytes);
    let suffixed = setup_continuation_reference(suffixed_bytes);
    let missing_dot = setup_continuation_reference(missing_dot_bytes);
    let misplaced = setup_continuation_reference(misplaced_bytes);
    let wrong_case = setup_continuation_reference(wrong_case_bytes);
    let ghost prefix = seq![99u8, 109u8, 97u8, 49u8, 46u8, 99u8, 111u8, 110u8, 116u8, 46u8];
    let ghost leading_bytes = reference@.subrange(0, 10);
    let ghost expected = reference@.len() >= 10 && leading_bytes =~= prefix;
    proof {
        assert(exact_bytes@ =~= prefix);
        assert(suffixed_bytes@ =~= prefix.push(120));
        assert(reference@.len() >= 10 ==> leading_bytes.len() == prefix.len());
        assert forall |i: int| 0 <= i < 10 && reference@.len() >= 10
            implies #[trigger] leading_bytes[i] == reference@[i] by {};
    }
    assert(actual == expected && exact && suffixed && !missing_dot && !misplaced && !wrong_case); // checks setup_continuation_reference_rule with setup_event_flow_cases::check_continuation_prefix in bot_setup::bot_setup_continuation_prefix_is_exact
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

pub fn check_continuation_event_identity(
    current: ContinuationEventIdentity, retained: ContinuationEventIdentity,
) {
    let ghost same_provider = match (current.provider_conversation, retained.provider_conversation) {
        (Some(left), Some(right)) => left@ == right@,
        (None, None) => true,
        _ => false,
    };
    let ghost equal = same_provider && current.source@ == retained.source@
        && current.conversation@ == retained.conversation@ && current.event@ == retained.event@
        && current.reference@ == retained.reference@;
    let actual = continuation_event_identity_matches(current, retained);
    let identity = ContinuationEventIdentity {
        provider_conversation: Some("external"), source: "source", conversation: "chat",
        event: "event", reference: "retained",
    };
    let accepted = continuation_event_identity_matches(identity, identity);
    let refused = continuation_event_identity_matches(
        ContinuationEventIdentity { reference: "new", ..identity },
        identity,
    );
    assert(actual == equal && accepted && !refused); // checks continuation_event_identity_rule with setup_event_flow_cases::check_continuation_event_identity in bot_setup::bot_setup_continuation_preserves_original_event_and_route
}

pub fn check_continuation_timestamp(matches: bool, timestamp: Option<&str>) {
    let actual = continuation_timestamp(matches, timestamp);
    let accepted = continuation_timestamp(true, Some("2026-09-22T07:04:02Z"));
    let changed = continuation_timestamp(false, Some("2026-09-22T07:04:02Z"));
    let missing = continuation_timestamp(true, None);
    assert((match (matches, timestamp, actual) {
        (true, Some(given), Some(replayed)) => replayed@ == given@,
        (false, _, None) | (true, None, None) => true,
        _ => false,
    }) && (accepted matches Some(value) && value@ == "2026-09-22T07:04:02Z"@)
        && changed is None && missing is None); // checks continuation_timestamp_rule with setup_event_flow_cases::check_continuation_timestamp in bot_setup::bot_setup_continuation_preserves_original_event_and_route
}

}
