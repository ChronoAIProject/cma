//! Classify the actual ACP headers and retain permission locator identity.
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("acp_inbound_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InboundMethod {
    None,
    Subscription,
    Update,
    Permission,
    SignIn,
    Unknown,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbound_method_rule(method, result)))]
pub fn inbound_method(method: Option<&str>) -> InboundMethod {
    let Some(method) = method else { return InboundMethod::None; };
    if method == "cma/codex/credentials" {
        InboundMethod::Subscription
    } else if method == "session/update" {
        InboundMethod::Update
    } else if method == "session/request_permission" {
        InboundMethod::Permission
    } else if method == "elicitation/create" {
        InboundMethod::SignIn
    } else {
        InboundMethod::Unknown
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbound_response_rule(id_present, method_present, result)))]
pub fn inbound_response(id_present: bool, method_present: bool) -> bool {
    id_present && !method_present
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbound_terminal_rule(error_present, stop_reason_present, result)))]
pub fn inbound_terminal(error_present: bool, stop_reason_present: Option<bool>) -> bool {
    error_present || matches!(stop_reason_present, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures passive_terminal_rule(already_completed, id_valid, outcome, result)))]
pub fn passive_terminal(already_completed: bool, id_valid: Option<bool>, outcome: Option<bool>) -> bool {
    !already_completed && matches!(id_valid, Some(true)) && matches!(outcome, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inbound_scope_activity_rule(activity, owns_prompt, result)))]
pub fn inbound_scope_activity(activity: bool, owns_prompt: bool) -> bool {
    activity && !owns_prompt
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures locator_identity_rule(actual, expected, result)))]
pub fn locator_identity(actual: &str, expected: &str) -> bool {
    actual == expected
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures locator_scope_rule(version, expected_version, session, expected_session, result)))]
pub fn locator_scope(version: u8, expected_version: u8, session: &str, expected_session: &str) -> bool {
    version == expected_version && session == expected_session
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures locator_allowed_rule(scope, call_valid, result)))]
pub fn locator_allowed(scope: bool, call_valid: Option<bool>) -> bool {
    scope && matches!(call_valid, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyPermissionDecision { Allow, Deny, Abort }

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegacyPermissionKind { AllowOnce, AllowAlways, RejectOnce, RejectAlways }

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_permission_preferences_rule(decision, result)))]
pub fn legacy_permission_preferences(decision: LegacyPermissionDecision) -> Option<(LegacyPermissionKind, LegacyPermissionKind)> {
    use LegacyPermissionKind::*;
    match decision {
        LegacyPermissionDecision::Allow => Some((AllowOnce, AllowAlways)),
        LegacyPermissionDecision::Deny => Some((RejectOnce, RejectAlways)),
        LegacyPermissionDecision::Abort => None,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_permission_answer_rule(first, second, result)))]
pub fn legacy_permission_answer<'a, T>(first: Option<&'a T>, second: Option<&'a T>) -> Option<&'a T> {
    match first {
        Some(value) => Some(value),
        None => second,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(selected =>
    requires legacy_option_match_answers(rows, matches),
    ensures legacy_first_matching_rule(rows, matches, selected),
))]
pub fn legacy_first_matching<'a, T, F: Fn(&'a T) -> bool>(rows: &'a [T], matches: F) -> Option<usize> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(), legacy_option_match_answers(rows, matches),
            forall |i: int| 0 <= i < index ==> !#[trigger] legacy_option_matches(&rows@[i], matches),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(legacy_option_match_answer(&rows@[index as int], matches));
        }
        let matched = matches(&rows[index]);
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(legacy_option_matches(&rows@[index as int], matches) == matched);
        }
        if matched {
            return Some(index);
        }
        index += 1;
    }
    None
}


#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionObservationRoute<T> {
    Retained(T),
    InspectLegacy,
    Skip,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures session_observation_route_rule(retained, counted, route)))]
pub fn session_observation_route<T>(retained: Option<T>, counted: bool) -> SessionObservationRoute<T> {
    match retained {
        Some(update) => SessionObservationRoute::Retained(update),
        None if !counted => SessionObservationRoute::InspectLegacy,
        None => SessionObservationRoute::Skip,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionDecodeRoute<T> {
    Legacy(Option<T>),
    Admitted(T),
    MissingOwner,
}

#[cfg_attr(verus_keep_ghost, verus_spec(route => ensures session_decode_route_rule(admitted, typed, route)))]
pub fn session_decode_route<T>(admitted: bool, typed: Option<T>) -> SessionDecodeRoute<T> {
    match (admitted, typed) {
        (false, typed) => SessionDecodeRoute::Legacy(typed),
        (true, Some(update)) => SessionDecodeRoute::Admitted(update),
        (true, None) => SessionDecodeRoute::MissingOwner,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(consumed => ensures orphan_marker_consumed_rule(previous, consumed)))]
pub fn orphan_marker_consumed(previous: Option<bool>) -> bool {
    previous == Some(true)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LocatorRefusal {
    Request,
    Encoding,
    Scope,
}

#[cfg_attr(verus_keep_ghost, verus_spec(message => ensures locator_refusal_message_rule(refusal, message)))]
pub fn locator_refusal_message(refusal: LocatorRefusal) -> &'static str {
    match refusal {
        LocatorRefusal::Request => "permission locator does not belong to this request",
        LocatorRefusal::Encoding => "permission locator is not readable",
        LocatorRefusal::Scope => "permission locator belongs to another conversation or version",
    }
}
