use cma_sandbox_domain::turn_timeout::approval::resolution::ApprovalResolution;
use cma_sandbox_domain::turn_timeout::state::*;
use cma_sandbox_domain::turn_timeout::stored_forms::*;
use vstd::prelude::*;

verus! {

pub fn check_cause() {
    let denied = cause_form(TurnTimeoutCause::ApprovalDenied);
    assert(denied.0 == 2 && denied.1@ == "approval_denied"@); // checks cause_form_rule with turn_timeout_stored_forms_client::check_cause in turn_timeout::stored_timeout_tags_are_unchanged
    let read = stored_cause(2);
    assert(read == Some(TurnTimeoutCause::ApprovalDenied)); // checks stored_cause_rule with turn_timeout_stored_forms_client::check_cause in turn_timeout::stored_timeout_tags_are_unchanged
}

pub fn check_effect() {
    let unsent = effect_form(TimeoutEffectState::NotSent);
    assert(unsent.0 == 2 && unsent.1@ == "not_sent"@); // checks effect_form_rule with turn_timeout_stored_forms_client::check_effect in turn_timeout::stored_timeout_tags_are_unchanged
    let read = stored_effect(1);
    assert(read == Some(TimeoutEffectState::Dispatched)); // checks stored_effect_rule with turn_timeout_stored_forms_client::check_effect in turn_timeout::stored_timeout_tags_are_unchanged
}

pub fn check_resolution() {
    let expired = resolution_form(ApprovalResolution::Expired);
    assert(expired.0 == 2 && expired.1@ == "expired"@); // checks resolution_form_rule with turn_timeout_stored_forms_client::check_resolution in turn_timeout::stored_timeout_tags_are_unchanged
    let read = stored_resolution(0);
    assert(read == Some(ApprovalResolution::Approved)); // checks stored_resolution_rule with turn_timeout_stored_forms_client::check_resolution in turn_timeout::stored_timeout_tags_are_unchanged
}

pub fn check_disposition(at: i64) {
    let ended = TimeoutDisposition::Terminal { committed_at_ms: at, effect: TimeoutEffectState::NotSent };
    let written = disposition_form(ended);
    assert(written.0@ == "terminal"@ && written.1 == Some((at, TimeoutEffectState::NotSent))); // checks disposition_form_rule with turn_timeout_stored_forms_client::check_disposition in turn_timeout::stored_timeout_tags_are_unchanged
    let read = stored_disposition(2, Some((at, TimeoutEffectState::NotSent)));
    assert(read == Some(ended)); // checks stored_disposition_rule with turn_timeout_stored_forms_client::check_disposition in turn_timeout::stored_timeout_tags_are_unchanged
}

} // verus!
