use cma_conversation_service::browser_observation_rules::*;
use vstd::prelude::*;

verus! {


pub fn explicit_switch_precedes_release_and_observer_status() {
    let toggle = browser_observation_action(Some(false), true, true);
    let release = browser_observation_action(None, true, true);
    let observe = browser_observation_action(None, false, true);
    let status = browser_observation_action(None, false, false);
    assert(toggle == BrowserObservationAction::SetEnabled(false) && release == BrowserObservationAction::Release && observe == BrowserObservationAction::Observe && status == BrowserObservationAction::Status); // checks browser_observation_action_rule with explicit_switch_precedes_release_and_observer_status in browser_observation_rules::explicit_switch_precedes_release_and_observer_status
}

pub fn observer_rejects_empty_underscore_and_overlong_values() {
    let allowed = browser_observer_spelling(&[b'A', b'-', b'3']);
    let empty = browser_observer_spelling(&[]);
    let underscore = browser_observer_spelling(&[b'_']);
    let invalid_start = browser_observer_spelling(&[b'_', b'A']);
    let invalid_end = browser_observer_spelling(&[b'A', b'_']);
    let last = browser_observer_spelling(&[b'a'; 64]);
    let too_long = browser_observer_spelling(&[b'a'; 65]);
    assert(allowed && !empty && !underscore && !invalid_start && !invalid_end && last && !too_long); // checks browser_observer_spelling_rule with observer_rejects_empty_underscore_and_overlong_values in browser_observation_rules::observer_rejects_empty_underscore_and_overlong_values
}

pub fn only_a_frameless_idle_receipt_may_differ_in_context() {
    let expected = ObservationIdentity { agent: "agent", boot: "new", context: Some("one") };
    let other = ObservationIdentity { agent: "agent", boot: "new", context: Some("two") };
    let boot = ObservationIdentity { agent: "agent", boot: "old", context: Some("one") };
    let validate = browser_observation_receipt(expected, expected, None, true, false);
    let retained = browser_observation_receipt(expected, expected, Some(true), true, false);
    let idle = browser_observation_receipt(expected, other, Some(true), false, true);
    let framed = browser_observation_receipt(expected, other, Some(true), true, true);
    let wrong_boot = browser_observation_receipt(expected, boot, Some(true), false, true);
    proof { reveal_strlit("agent"); reveal_strlit("new"); reveal_strlit("old"); reveal_strlit("one"); reveal_strlit("two"); }
    assert(validate == ObservationReceipt::Validate && retained == ObservationReceipt::Accept && idle == ObservationReceipt::Accept && framed == ObservationReceipt::Conflict && wrong_boot == ObservationReceipt::Conflict); // checks browser_observation_receipt_rule with only_a_frameless_idle_receipt_may_differ_in_context in browser_observation_rules::only_a_frameless_idle_receipt_may_differ_in_context
}

pub fn disable_skips_enable_permission_even_when_denied() {
    let disable = browser_enable_permission(BrowserObservationAction::SetEnabled(false), Some(false));
    let absent = browser_enable_permission(BrowserObservationAction::SetEnabled(true), None);
    let denied = browser_enable_permission(BrowserObservationAction::SetEnabled(true), Some(false));
    let allowed = browser_enable_permission(BrowserObservationAction::SetEnabled(true), Some(true));
    assert(disable == BrowserEnable::Proceed && absent == BrowserEnable::CheckPermission && denied == BrowserEnable::Refuse && allowed == BrowserEnable::Proceed); // checks browser_enable_permission_rule with disable_skips_enable_permission_even_when_denied in browser_observation_rules::disable_skips_enable_permission_even_when_denied
}

pub fn unsupported_precedes_paused_and_runtime_is_only_available_when_active() {
    let unsupported = browser_feature_probe(false, false);
    let paused = browser_feature_probe(true, false);
    let active = browser_feature_probe(true, true);
    assert(unsupported == BrowserProbe::Unsupported && paused == BrowserProbe::Paused && active == BrowserProbe::Runtime); // checks browser_feature_probe_rule with unsupported_precedes_paused_and_runtime_is_only_available_when_active in browser_observation_rules::unsupported_precedes_paused_and_runtime_is_only_available_when_active
}

}
