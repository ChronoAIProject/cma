use cma_usage::{measured_prepare_rules::MeasuredPrepareResource, measured_repair_rules::*};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {
pub fn retained_repair_never_changes_issuer_or_accepts_a_hold() {
    proof { reveal_strlit("issuer"); reveal_strlit("other"); }
    let scope = MeasuredRepairSource { stream: "m", epoch: "e", owner: "owner", issuer: "issuer", namespace: "ns", sandbox: "s" };
    let other = MeasuredRepairSource { issuer: "other", ..scope };
    let retained = MeasuredRepairManifest { version: 1, hold: None, minute: 120, source: "a", scope };
    let held = MeasuredRepairManifest { hold: Some("gap"), ..retained };
    let accepted = measured_repair_scope(&retained, &scope, "a", 120);
    let foreign = measured_repair_scope(&retained, &other, "a", 120);
    let blocked = measured_repair_scope(&held, &scope, "a", 120);
    assert(accepted && !foreign && !blocked); // checks measured_repair_scope_rule as measured_repair_scope with measured_repair_rules::retained_repair_never_changes_issuer_or_accepts_a_hold in measured_repair_boundary::retained_scope_requires_the_original_issuer
}

pub fn retained_repair_checks_both_resource_dimensions() {
    proof { reveal_strlit("current"); reveal_strlit("former"); }
    let resource = MeasuredPrepareResource {runtime_id: Some("runtime"), runtime_generation: Some(4), home_id: Some("home"), home_generation: Some("current")};
    let replaced = MeasuredPrepareResource {home_generation: Some("former"), ..resource};
    let accepted = measured_repair_predecessor("retained", "retained", resource, resource);
    let refused = measured_repair_predecessor("retained", "retained", resource, replaced);
    assert(accepted && !refused); // checks measured_repair_predecessor_rule as measured_repair_predecessor with measured_repair_rules::retained_repair_checks_both_resource_dimensions in measured_repair_boundary::same_event_does_not_authorize_changed_resource
}

pub fn completed_request_precedes_preview_and_apply() {
    let complete = measured_repair_request_plan(true, false);
    let preview = measured_repair_request_plan(false, false);
    let apply = measured_repair_request_plan(false, true);
    assert(complete is Complete && preview is Preview && apply is Apply); // checks measured_repair_request_plan_rule as measured_repair_request_plan with measured_repair_rules::completed_request_precedes_preview_and_apply in measured_repair_boundary::completed_requests_do_not_reenter_repair
}

pub fn repair_failures_keep_the_original_precedence() {
    let both = measured_repair_finish(Err(7u8), Err(9u8));
    let releasing = measured_repair_finish(Ok(true), Err(9u8));
    let held = measured_repair_finish::<u8>(Ok(false), Ok(()));
    assert(both == Err(7) && releasing == Err(9) && held == Ok(false)); // checks measured_repair_finish_rule as measured_repair_finish with measured_repair_rules::repair_failures_keep_the_original_precedence in measured_repair_boundary::failed_repair_takes_precedence_over_release
}

pub fn retained_repair_enforces_the_signed_minute_and_both_identifiers(valid: &str, evidence: &str, wrong: &str)
    requires valid.spec_bytes() == seq![b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'-', b'4', b'0', b'0', b'0', b'-', b'e', b'0', b'0', b'0', b'-', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'0', b'2'],
        evidence.spec_bytes() == Seq::new(64, |_: int| b'a'),
        wrong.spec_bytes() == seq![b'g'],
{
    let accepted = measured_repair_admission(valid, valid, evidence, 9_223_372_036_854_660);
    let overflow = measured_repair_admission(valid, valid, evidence, 9_223_372_036_854_720);
    let not_aligned = measured_repair_admission(valid, valid, evidence, 121);
    let wrong_predecessor = measured_repair_admission(valid, wrong, evidence, 120);
    assert(accepted && !overflow && !not_aligned && !wrong_predecessor); // checks measured_repair_admission_rule as measured_repair_admission with measured_repair_rules::retained_repair_enforces_the_signed_minute_and_both_identifiers in measured_repair_boundary::key_admission_keeps_the_original_wire_format_and_upper_minute
}

pub fn pending_repair_must_read_the_authoritative_hold_before_publication() {
    let malformed = measured_repair_attempt(None, None);
    let complete = measured_repair_attempt(Some(true), None);
    let unread = measured_repair_attempt(Some(false), None);
    let pending = measured_repair_attempt(Some(false), Some(true));
    let publish = measured_repair_attempt(Some(false), Some(false));
    assert(malformed is Corrupt && complete is Complete && unread is ReadHold && pending is Pending && publish is Publish); // checks measured_repair_attempt_rule as measured_repair_attempt with measured_repair_rules::pending_repair_must_read_the_authoritative_hold_before_publication in measured_repair_boundary::repair_waits_for_the_hold_read_and_refuses_malformed_completion
}

}
