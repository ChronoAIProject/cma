use cma_sandbox_adapter::hosted_acp_inbound_policy::*;
use vstd::prelude::*;

verus! {

pub fn method(input: Option<&str>) {
    let result = inbound_method(input);
    let credentials = inbound_method(Some("cma/codex/credentials"));
    let update = inbound_method(Some("session/update"));
    let permission = inbound_method(Some("session/request_permission"));
    let sign_in = inbound_method(Some("elicitation/create"));
    let unknown = inbound_method(Some("x"));
    let missing = inbound_method(None);
    assert(result == match input { None => InboundMethod::None, Some(value) => if value@ == "cma/codex/credentials"@ { InboundMethod::Subscription } else if value@ == "session/update"@ { InboundMethod::Update } else if value@ == "session/request_permission"@ { InboundMethod::Permission } else if value@ == "elicitation/create"@ { InboundMethod::SignIn } else { InboundMethod::Unknown } } && credentials == InboundMethod::Subscription && update == InboundMethod::Update && permission == InboundMethod::Permission && sign_in == InboundMethod::SignIn && unknown == InboundMethod::Unknown && missing == InboundMethod::None); // checks inbound_method_rule with acp_inbound_policy::method in acp_inbound_policy::inbound_frames_use_actual_json_headers
}

pub fn response(id: bool, method: bool) {
    let result = inbound_response(id,method);
    let missing = inbound_response(false,false);
    let response = inbound_response(true,false);
    let request = inbound_response(true,true);
    assert(result == (id && !method) && !missing && response && !request); // checks inbound_response_rule with acp_inbound_policy::response in acp_inbound_policy::inbound_frames_use_actual_json_headers
}

pub fn terminal(error: bool, stop: Option<bool>) {
    let result = inbound_terminal(error,stop);
    let missing = inbound_terminal(false,None);
    let error_only = inbound_terminal(true,None);
    let stop_only = inbound_terminal(false,Some(true));
    assert(result == (error || stop == Some(true)) && !missing && error_only && stop_only); // checks inbound_terminal_rule with acp_inbound_policy::terminal in acp_inbound_policy::inbound_frames_use_actual_json_headers
}

pub fn passive(previous: bool, valid: Option<bool>, outcome: Option<bool>) {
    let result = passive_terminal(previous,valid,outcome);
    let allowed = passive_terminal(false,Some(true),Some(true));
    let completed = passive_terminal(true,Some(true),Some(true));
    let missing = passive_terminal(false,None,Some(true));
    assert(result == (!previous && valid == Some(true) && outcome == Some(true)) && allowed && !completed && !missing); // checks passive_terminal_rule with acp_inbound_policy::passive in acp_inbound_policy::inbound_frames_use_actual_json_headers
}

pub fn scope(activity: bool, owns: bool) {
    let result = inbound_scope_activity(activity,owns);
    let lost = inbound_scope_activity(true,false);
    let owned = inbound_scope_activity(true,true);
    assert(result == (activity && !owns) && lost && !owned); // checks inbound_scope_activity_rule with acp_inbound_policy::scope in acp_inbound_policy::inbound_frames_use_actual_json_headers
}

pub fn identity(actual: &str, expected: &str) {
    let result = locator_identity(actual,expected);
    let matched = locator_identity("x","x");
    let different = locator_identity("x","y");
    assert(result == (actual@ == expected@) && matched && !different); // checks locator_identity_rule with acp_inbound_policy::identity in acp_inbound_policy::retained_locator_keeps_exact_original_refusals
}

pub fn locator_session(version: u8, expected_version: u8, session: &str, expected_session: &str) {
    let result = locator_scope(version,expected_version,session,expected_session);
    let matched = locator_scope(1,1,"x","x");
    let different_version = locator_scope(2,1,"x","x");
    let different_session = locator_scope(1,1,"x","y");
    assert(result == (version == expected_version && session@ == expected_session@) && matched && !different_version && !different_session); // checks locator_scope_rule with acp_inbound_policy::locator_session in acp_inbound_policy::retained_locator_keeps_exact_original_refusals
}

pub fn valid_locator(scope: bool, call: Option<bool>) {
    let result = locator_allowed(scope,call);
    let foreign = locator_allowed(false,Some(true));
    let malformed = locator_allowed(true,Some(false));
    let valid = locator_allowed(true,Some(true));
    assert(result == (scope && call == Some(true)) && !foreign && !malformed && valid); // checks locator_allowed_rule with acp_inbound_policy::valid_locator in acp_inbound_policy::retained_locator_keeps_exact_original_refusals
}

pub fn preferences(decision: LegacyPermissionDecision) {
    use LegacyPermissionDecision::*;
    use LegacyPermissionKind::*;
    let result = legacy_permission_preferences(decision);
    let allow = legacy_permission_preferences(Allow);
    let deny = legacy_permission_preferences(Deny);
    let abort = legacy_permission_preferences(Abort);
    assert(result == (match decision { Allow => Some((AllowOnce, AllowAlways)), Deny => Some((RejectOnce, RejectAlways)), Abort => None }) && allow == Some((AllowOnce,AllowAlways)) && deny == Some((RejectOnce,RejectAlways)) && abort is None); // checks legacy_permission_preferences_rule with acp_inbound_policy::preferences in acp_inbound_policy::legacy_permission_reply_preserves_first_preferred_original_option
}

pub fn chosen<T>(first: Option<&T>, second: Option<&T>) {
    let result = legacy_permission_answer(first,second);
    let a=11u64;
    let b=12u64;
    let preferred = legacy_permission_answer(Some(&a),Some(&b));
    let fallback = legacy_permission_answer(None,Some(&b));
    let absent = legacy_permission_answer::<u64>(None,None);
    assert(result == (if first is Some { first } else { second }) && preferred == Some(&a) && fallback == Some(&b) && absent is None); // checks legacy_permission_answer_rule with acp_inbound_policy::chosen in acp_inbound_policy::legacy_permission_reply_preserves_first_preferred_original_option
}

pub fn same_kind_first() {
    let rows: &[u8] = &[1,7,7,9];
    let matches = |row: &u8| -> (value: bool) ensures value == (*row == 7) { *row == 7 };
    let result = legacy_first_matching(rows, matches);
    proof {
        assert(rows@ =~= seq![1u8,7u8,7u8,9u8]);
        assert(matches.ensures((&rows@[0],), false));
        assert(!matches.ensures((&rows@[0],), true));
        assert(matches.ensures((&rows@[1],), true));
        assert(!legacy_option_matches(&rows@[0], matches));
        assert(legacy_option_matches(&rows@[1], matches));
        match result {
            Some(index) => {
                if index < 1 {
                    assert(index == 0);
                    assert(matches.ensures((&rows@[index as int],), true));
                } else if index > 1 {
                    assert(!matches.ensures((&rows@[1],), true));
                }
            },
            None => {},
        }
    }
    assert(result == Some(1)); // checks legacy_first_matching_rule with acp_inbound_policy::same_kind_first in acp_inbound_policy::legacy_permission_reply_preserves_first_preferred_original_option
}

proof fn original_slice_selects_exactly_one_first<'a, T, F: Fn(&'a T) -> bool>(
    rows: &'a [T], matches: F, one: Option<usize>, other: Option<usize>,
)
    requires
        legacy_option_match_answers(rows, matches),
        legacy_first_matching_rule(rows, matches, one),
        legacy_first_matching_rule(rows, matches, other),
    ensures one == other,
{
    match (one, other) {
        (Some(i), Some(j)) => {
            assert(legacy_option_matches(&rows@[i as int], matches));
            assert(legacy_option_matches(&rows@[j as int], matches));
        },
        (Some(i), None) | (None, Some(i)) => {
            assert(legacy_option_matches(&rows@[i as int], matches));
        },
        (None, None) => {},
    }
}


pub fn session_observation<T>(retained: Option<T>, counted: bool) {
    let ghost original = retained;
    let ghost expected = match original {
        Some(update) => SessionObservationRoute::Retained(update),
        None if !counted => SessionObservationRoute::InspectLegacy,
        None => SessionObservationRoute::Skip,
    };
    let selected = session_observation_route(retained, counted);
    let kept = session_observation_route(Some(7u8), true);
    let legacy = session_observation_route::<u8>(None, false);
    let skip = session_observation_route::<u8>(None, true);
    assert(selected == expected && kept == SessionObservationRoute::Retained(7u8) && legacy == SessionObservationRoute::InspectLegacy && skip == SessionObservationRoute::Skip); // checks session_observation_route_rule with acp_inbound_policy::session_observation in hosted::live::acp::output::observation_retention_tests::pressure_precedes_cursor_effect_and_ack_then_exact_retry_succeeds
}

pub fn session_decode<T>(admitted: bool, typed: Option<T>) {
    let ghost original = typed;
    let ghost expected = match (admitted, original) {
        (false, input) => SessionDecodeRoute::Legacy(input),
        (true, Some(input)) => SessionDecodeRoute::Admitted(input),
        (true, None) => SessionDecodeRoute::MissingOwner,
    };
    let selected = session_decode_route(admitted, typed);
    let legacy = session_decode_route(false, Some(7u8));
    let owned = session_decode_route(true, Some(9u8));
    let missing = session_decode_route::<u8>(true, None);
    assert(selected == expected && legacy == SessionDecodeRoute::Legacy(Some(7u8)) && owned == SessionDecodeRoute::Admitted(9u8) && missing == SessionDecodeRoute::MissingOwner); // checks session_decode_route_rule with acp_inbound_policy::session_decode in hosted::live::acp::ingress::tests::inbound_missing_owner_refuses_before_delivery
}

pub fn orphan_consumption(previous: Option<bool>) {
    let actual = orphan_marker_consumed(previous);
    let absent = orphan_marker_consumed(None);
    let unused = orphan_marker_consumed(Some(false));
    let held = orphan_marker_consumed(Some(true));
    assert(actual == (previous == Some(true)) && !absent && !unused && held); // checks orphan_marker_consumed_rule with acp_inbound_policy::orphan_consumption in hosted::live::acp::tests::reconnect_turn_tests::orphan_terminal_tests::orphan_permission_numeric_result_cannot_emit_an_unscoped_terminal
}

pub fn locator_message(refusal: LocatorRefusal) {
    let ghost original = refusal;
    let ghost expected = match original {
        LocatorRefusal::Request => "permission locator does not belong to this request"@,
        LocatorRefusal::Encoding => "permission locator is not readable"@,
        LocatorRefusal::Scope => "permission locator belongs to another conversation or version"@,
    };
    let actual = locator_refusal_message(refusal);
    let request = locator_refusal_message(LocatorRefusal::Request);
    let encoding = locator_refusal_message(LocatorRefusal::Encoding);
    let scope = locator_refusal_message(LocatorRefusal::Scope);
    assert(actual@ == expected && request@ == "permission locator does not belong to this request"@ && encoding@ == "permission locator is not readable"@ && scope@ == "permission locator belongs to another conversation or version"@); // checks locator_refusal_message_rule with acp_inbound_policy::locator_message in hosted::live::acp::ingress::tests::restored_locator_refusals_keep_the_original_diagnostics
}

}
