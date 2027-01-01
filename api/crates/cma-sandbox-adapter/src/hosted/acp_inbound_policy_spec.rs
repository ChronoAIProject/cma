verus! {

pub open spec fn inbound_method_rule(method: Option<&str>, result: InboundMethod) -> bool {
    result == match method {
        None => InboundMethod::None,
        Some(value) => if value@ == "cma/codex/credentials"@ { InboundMethod::Subscription }
            else if value@ == "session/update"@ { InboundMethod::Update }
            else if value@ == "session/request_permission"@ { InboundMethod::Permission }
            else if value@ == "elicitation/create"@ { InboundMethod::SignIn }
            else { InboundMethod::Unknown },
    }
}

pub open spec fn inbound_response_rule(id_present: bool, method_present: bool, result: bool) -> bool {
    result <==> id_present && !method_present
}

pub open spec fn inbound_terminal_rule(error_present: bool, stop_reason_present: Option<bool>, result: bool) -> bool {
    result <==> error_present || stop_reason_present == Some(true)
}

pub open spec fn passive_terminal_rule(already_completed: bool, id_valid: Option<bool>, outcome: Option<bool>, result: bool) -> bool {
    result <==> !already_completed && id_valid == Some(true) && outcome == Some(true)
}

pub open spec fn inbound_scope_activity_rule(activity: bool, owns_prompt: bool, result: bool) -> bool {
    result <==> activity && !owns_prompt
}

pub open spec fn locator_identity_rule(actual: &str, expected: &str, result: bool) -> bool {
    result <==> actual@ == expected@
}

pub open spec fn locator_scope_rule(version: u8, expected_version: u8, session: &str, expected_session: &str, result: bool) -> bool {
    result <==> version == expected_version && session@ == expected_session@
}

pub open spec fn locator_allowed_rule(scope: bool, call_valid: Option<bool>, result: bool) -> bool {
    result <==> scope && call_valid == Some(true)
}

pub open spec fn legacy_permission_preferences_rule(
    decision: LegacyPermissionDecision, result: Option<(LegacyPermissionKind, LegacyPermissionKind)>,
) -> bool {
    result == match decision {
        LegacyPermissionDecision::Allow => Some((LegacyPermissionKind::AllowOnce, LegacyPermissionKind::AllowAlways)),
        LegacyPermissionDecision::Deny => Some((LegacyPermissionKind::RejectOnce, LegacyPermissionKind::RejectAlways)),
        LegacyPermissionDecision::Abort => None,
    }
}

pub open spec fn legacy_permission_answer_rule<T>(first: Option<&T>, second: Option<&T>, result: Option<&T>) -> bool {
    result == if first is Some { first } else { second }
}

#[verifier::prophetic]
pub open spec fn legacy_option_matches<'a, T, F: Fn(&'a T) -> bool>(row: &'a T, matches: F) -> bool {
    matches.ensures((row,), true)
}

#[verifier::prophetic]
pub open spec fn legacy_option_match_answer<'a, T, F: Fn(&'a T) -> bool>(row: &'a T, matches: F) -> bool {
    &&& matches.requires((row,))
    &&& (matches.ensures((row,), true) || matches.ensures((row,), false))
    &&& forall |one: bool, other: bool|
        #[trigger] matches.ensures((row,), one) && #[trigger] matches.ensures((row,), other) ==> one == other
}

#[verifier::prophetic]
pub open spec fn legacy_option_match_answers<'a, T, F: Fn(&'a T) -> bool>(rows: &'a [T], matches: F) -> bool {
    forall |i: int| 0 <= i < rows@.len()
        && (forall |past: int| 0 <= past < i ==> !#[trigger] legacy_option_matches(&rows@[past], matches))
        ==> #[trigger] legacy_option_match_answer(&rows@[i], matches)
}

#[verifier::prophetic]
pub open spec fn legacy_first_matching_rule<'a, T, F: Fn(&'a T) -> bool>(
    rows: &'a [T], matches: F, selected: Option<usize>,
) -> bool {
    match selected {
        Some(index) => index < rows@.len() && legacy_option_matches(&rows@[index as int], matches)
            && forall |i: int| 0 <= i < index ==> !#[trigger] legacy_option_matches(&rows@[i], matches),
        None => forall |i: int| 0 <= i < rows@.len() ==> !#[trigger] legacy_option_matches(&rows@[i], matches),
    }
}


pub open spec fn session_observation_route_rule<T>(retained: Option<T>, counted: bool, route: SessionObservationRoute<T>) -> bool {
    route == (match retained {
        Some(update) => SessionObservationRoute::Retained(update),
        None if !counted => SessionObservationRoute::InspectLegacy,
        None => SessionObservationRoute::Skip,
    })
}

pub open spec fn session_decode_route_rule<T>(admitted: bool, typed: Option<T>, route: SessionDecodeRoute<T>) -> bool {
    route == (match (admitted, typed) {
        (false, typed) => SessionDecodeRoute::Legacy(typed),
        (true, Some(update)) => SessionDecodeRoute::Admitted(update),
        (true, None) => SessionDecodeRoute::MissingOwner,
    })
}

pub open spec fn orphan_marker_consumed_rule(previous: Option<bool>, consumed: bool) -> bool {
    consumed <==> previous == Some(true)
}

pub open spec fn locator_refusal_message_rule(refusal: LocatorRefusal, message: &str) -> bool {
    message@ == (match refusal {
        LocatorRefusal::Request => "permission locator does not belong to this request"@,
        LocatorRefusal::Encoding => "permission locator is not readable"@,
        LocatorRefusal::Scope => "permission locator belongs to another conversation or version"@,
    })
}

}
