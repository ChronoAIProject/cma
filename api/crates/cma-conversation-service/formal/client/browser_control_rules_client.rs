use cma_conversation_service::browser_control_rules::*;
use vstd::prelude::*;

verus! {


pub fn status_with_operation_uses_management_permission_but_stays_a_read() {
    let plain = browser_control_access(true, false);
    let receipt = browser_control_access(true, true);
    let mutation = browser_control_access(false, false);
    assert(plain == ControlAccess::History && receipt == ControlAccess::OperationStatus && mutation == ControlAccess::Mutation); // checks browser_control_access_rule with status_with_operation_uses_management_permission_but_stays_a_read in browser_control_rules::status_with_operation_uses_management_permission_but_stays_a_read
}

pub fn missing_and_different_runtime_have_distinct_results() {
    let absent = browser_control_incarnation(None, "current");
    let stale = browser_control_incarnation(Some("old"), "current");
    let current = browser_control_incarnation(Some("current"), "current");
    proof { reveal_strlit("current"); reveal_strlit("old"); }
    assert(absent == IncarnationCheck::Missing && stale == IncarnationCheck::Conflict && current == IncarnationCheck::Current); // checks browser_control_incarnation_rule with missing_and_different_runtime_have_distinct_results in browser_control_rules::missing_and_different_runtime_have_distinct_results
}

pub fn recovery_requires_a_revision_after_expected_and_no_later_than_the_receipt() {
    let lower = browser_control_replayed(Some(10), Some(10), 15);
    let upper = browser_control_replayed(Some(10), Some(15), 15);
    let beyond = browser_control_replayed(Some(10), Some(16), 15);
    let missing = browser_control_replayed(Some(10), None, 15);
    assert(!lower && upper && !beyond && !missing); // checks browser_control_replayed_rule with recovery_requires_a_revision_after_expected_and_no_later_than_the_receipt in browser_control_rules::recovery_requires_a_revision_after_expected_and_no_later_than_the_receipt
}

pub fn unsupported_and_forbidden_never_reach_runtime_observation() {
    let unsupported = browser_control_feature(true, true, Some(false), true);
    let need_permission = browser_control_feature(true, false, None, true);
    let forbidden = browser_control_feature(true, false, Some(false), false);
    let disabled = browser_control_feature(true, false, Some(true), false);
    let observe = browser_control_feature(true, false, Some(true), true);
    assert(unsupported == ControlFeature::Unsupported && need_permission == ControlFeature::CheckPermission && forbidden == ControlFeature::Forbidden && disabled == ControlFeature::Disabled && observe == ControlFeature::Observe); // checks browser_control_feature_rule with unsupported_and_forbidden_never_reach_runtime_observation in browser_control_rules::unsupported_and_forbidden_never_reach_runtime_observation
}

pub fn exact_identity_precedes_status_then_context_validation() {
    let expected = BrowserControlIdentity { agent: "agent", boot: "boot", context: Some("context"), operation: Some("operation") };
    let foreign = browser_control_receipt(expected, "other", "boot", "context", Some("operation"), Some(true), Some(true));
    let boot = browser_control_receipt(expected, "agent", "previous", "context", Some("operation"), Some(true), Some(true));
    let out_of_scope = browser_control_receipt(expected, "agent", "boot", "other", Some("operation"), Some(true), Some(true));
    let operation = browser_control_receipt(expected, "agent", "boot", "context", None, Some(true), Some(true));
    let status = browser_control_receipt(expected, "agent", "boot", "context", Some("operation"), None, Some(true));
    let context = browser_control_receipt(expected, "agent", "boot", "context", Some("operation"), Some(true), None);
    let accepted = browser_control_receipt(expected, "agent", "boot", "context", Some("operation"), Some(true), Some(true));
    proof { reveal_strlit("agent"); reveal_strlit("boot"); reveal_strlit("context"); reveal_strlit("operation"); reveal_strlit("other"); reveal_strlit("previous"); }
    assert(foreign == ControlReceipt::Conflict && boot == ControlReceipt::Conflict && out_of_scope == ControlReceipt::Conflict && operation == ControlReceipt::Conflict && status == ControlReceipt::CheckStatus && context == ControlReceipt::CheckContext && accepted == ControlReceipt::Accept); // checks browser_control_receipt_rule with exact_identity_precedes_status_then_context_validation in browser_control_rules::exact_identity_precedes_status_then_context_validation
}

pub fn a_history_read_skips_client_key_parsing() {
    let history = browser_control_key(ControlAccess::History, Some(false));
    let status = browser_control_key(ControlAccess::OperationStatus, None);
    let refused = browser_control_key(ControlAccess::Mutation, Some(false));
    let allowed = browser_control_key(ControlAccess::Mutation, Some(true));
    assert(history == BrowserKeyRead::Use && status == BrowserKeyRead::Parse && refused == BrowserKeyRead::Refuse && allowed == BrowserKeyRead::Use); // checks browser_control_key_rule with a_history_read_skips_client_key_parsing in browser_control_rules::a_history_read_skips_client_key_parsing
}

pub fn return_and_status_skip_permission_but_mutations_recover_only_on_denial() {
    let bypassed = browser_takeover(true, Some(false));
    let permission = browser_takeover(false, None);
    let recover = browser_takeover(false, Some(false));
    let allowed = browser_takeover(false, Some(true));
    assert(bypassed == BrowserTakeover::Proceed && permission == BrowserTakeover::ReadPermission && recover == BrowserTakeover::RecoverExisting && allowed == BrowserTakeover::Proceed); // checks browser_takeover_rule with return_and_status_skip_permission_but_mutations_recover_only_on_denial in browser_control_rules::return_and_status_skip_permission_but_mutations_recover_only_on_denial
}

pub fn only_known_runtime_status_marks_control_available() {
    let known = browser_control_observation(true, false);
    let unsupported = browser_control_observation(false, true);
    let unknown = browser_control_observation(false, false);
    assert(known == BrowserControlObservation::Available && unsupported == BrowserControlObservation::Unsupported && unknown == BrowserControlObservation::Unknown); // checks browser_control_observation_rule with only_known_runtime_status_marks_control_available in browser_control_rules::only_known_runtime_status_marks_control_available
}

}
