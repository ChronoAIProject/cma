use cma_auth::{auth::records::RegistrationDecision, login_callback_rules::*};
use vstd::prelude::*;

verus! {

pub fn check_callback_code(error: Option<&str>, code: Option<&str>) {
    let result = select_callback_code(error, code);
    assert(error is Some ==> result is Cancelled);

    let declined = select_callback_code(Some("access_denied"), Some("a"));
    let missing = select_callback_code(None, None);
    let blank = select_callback_code(None, Some(""));
    let original = select_callback_code(None, Some(" a "));
    proof {
        reveal_strlit("");
        reveal_strlit(" a ");
        assert(" a "@[1] == 'a' && !'a'.is_whitespace());
    }
    assert(declined is Cancelled && missing is Missing && blank is Missing // checks login_callback_code_rule with login_callback_code_client::check_callback_code in sign_in_boundary::callback_code_keeps_provider_error_priority_and_original_text
        && (original matches CallbackCode::Exchange(code) && code@ == " a "@));
}


pub fn check_callback_entry(provider: bool, state: Option<&str>) {
    let actual = select_callback_entry(provider, state);
    let disabled = select_callback_entry(false, Some("state"));
    let missing = select_callback_entry(true, None);
    let bound = select_callback_entry(true, Some("state"));
    assert((actual matches CallbackEntry::ReadBinding(value) ==> provider && (state matches Some(expected) && expected@ == value@)) && disabled is Redirect && missing is MissingState && (bound matches CallbackEntry::ReadBinding(value) && value@ == "state"@)); // checks login_callback_entry_rule with login_callback_code_client::check_callback_entry in sign_in_boundary::callback_entry_and_custody_keep_the_original_attempt
}

pub fn check_callback_custody(remaining: Option<u128>, reserved: bool) {
    let actual = select_callback_custody(remaining, reserved);
    let legacy = select_callback_custody(Some(1), false);
    let current = select_callback_custody(Some(1), true);
    let expired = select_callback_custody(Some(0), false);
    let elapsed = select_callback_custody(None, true);
    assert((actual is Reserve <==> !reserved && remaining is Some && remaining->Some_0 > 0) && legacy is Reserve && current is Continue && expired is Expired && elapsed is Expired); // checks login_callback_custody_rule with login_callback_code_client::check_callback_custody in sign_in_boundary::callback_entry_and_custody_keep_the_original_attempt
}

pub fn check_callback_write(write: Result<bool, u64>) {
    let actual = select_callback_write(write);
    let committed = select_callback_write::<u64>(Ok(true));
    let superseded = select_callback_write::<u64>(Ok(false));
    let failure = select_callback_write(Err(13u64));
    assert((actual is Committed <==> write == Ok(true)) && committed is Committed && superseded is Superseded && (failure matches CallbackWrite::Failed(error) && error == 13)); // checks login_callback_write_rule with login_callback_code_client::check_callback_write in sign_in_boundary::callback_publication_requires_an_acknowledged_write
}

pub fn check_callback_cleanup(set_cookie: bool, silent: bool, redirect: bool) {
    let plan = plan_callback_cleanup(set_cookie, silent, redirect);
    let failure = plan_callback_cleanup(false, true, false);
    let ordinary = plan_callback_cleanup(false, false, false);
    let success = plan_callback_cleanup(true, true, true);
    assert((plan.revoke_binding == !set_cookie) && (plan.replace_with_return_redirect == (silent && !redirect)) && failure.revoke_binding && failure.replace_with_return_redirect && ordinary.revoke_binding && !ordinary.replace_with_return_redirect && !success.revoke_binding && !success.replace_with_return_redirect); // checks login_callback_cleanup_rule with login_callback_code_client::check_callback_cleanup in sign_in_boundary::callback_cleanup_uses_cookie_and_silent_response_separately
}

pub fn check_callback_lifetime(seconds: Option<u64>) {
    let actual = callback_lifetime_seconds(seconds);
    let defaulted = callback_lifetime_seconds(None);
    let zero = callback_lifetime_seconds(Some(0));
    let edge = callback_lifetime_seconds(Some(86400));
    let limited = callback_lifetime_seconds(Some(86401));
    assert(actual <= 86400 && defaulted == 900 && zero == 0 && edge == 86400 && limited == 86400); // checks login_callback_lifetime_rule with login_callback_code_client::check_callback_lifetime in sign_in_boundary::callback_lifetime_and_explicit_time_keep_their_bounds
}

pub fn check_callback_explicit_start(silent: bool, time: Option<u64>) {
    let actual = callback_explicit_start(silent, time);
    let absent = callback_explicit_start::<u64>(false, None);
    let present = callback_explicit_start(false, Some(17u64));
    let silent_with_time = callback_explicit_start(true, Some(17u64));
    assert((actual is Stored ==> !silent && (actual matches ExplicitStart::Stored(t) && time == Some(t))) && absent is FromExpiry && silent_with_time is Silent && (present matches ExplicitStart::Stored(time) && time == 17)); // checks login_callback_explicit_start_rule with login_callback_code_client::check_callback_explicit_start in sign_in_boundary::callback_lifetime_and_explicit_time_keep_their_bounds
}


pub fn check_silent_callback(error: Option<&str>, signed_out: bool, consented: bool) {
    let actual = select_silent_callback(error, signed_out, consented);
    let may_consent = select_silent_callback(Some("consent_required"), false, false);
    let while_signed_out = select_silent_callback(Some("consent_required"), true, false);
    let repeated = select_silent_callback(Some("consent_required"), false, true);
    let clear = select_silent_callback(None, false, false);
    proof {
        reveal_strlit("consent_required");
    }
    assert((actual is Continue <==> error is None && !signed_out) && may_consent is Consent && repeated is Return && while_signed_out is Return && clear is Continue); // checks login_callback_silent_rule with login_callback_code_client::check_silent_callback in sign_in_boundary::silent_callback_only_retries_consent_once
}

pub fn check_silent_state(state: &[u8]) {
    let actual = callback_has_silent_state(state);
    let silent = callback_has_silent_state(&[b's', b'.', b'x']);
    let explicit = callback_has_silent_state(&[b's']);
    let embedded = callback_has_silent_state(&[b'x', b's', b'.']);
    assert((actual ==> state@.len() >= 2 && state@[0] == b's' && state@[1] == b'.') && silent && !explicit && !embedded); // checks login_callback_silent_state_rule with login_callback_code_client::check_silent_state in sign_in_boundary::silent_callback_only_retries_consent_once
}

pub fn check_callback_target(destination: Option<&str>) {
    let actual = callback_target(destination);
    let fallback = callback_target(None);
    let returned = callback_target(Some("/usage"));
    assert((destination matches Some(expected) ==> actual@ == expected@) && fallback@ == "/"@ && returned@ == "/usage"@); // checks login_callback_target_rule with login_callback_code_client::check_callback_target in sign_in_boundary::silent_callback_only_retries_consent_once
}


pub fn check_consumed_attempt(input: Result<Option<(u64, bool)>, u64>, actor_route: bool) {
    let result = accept_consumed_attempt(input, actor_route);
    let account = accept_consumed_attempt::<u64, u64>(Ok(Some((17, false))), false);
    let actor = accept_consumed_attempt::<u64, u64>(Ok(Some((41, true))), true);
    let wrong_route = accept_consumed_attempt::<u64, u64>(Ok(Some((41, true))), false);
    let missing = accept_consumed_attempt::<u64, u64>(Ok(None), true);
    let failed = accept_consumed_attempt::<u64, u64>(Err(9), true);
    assert((result matches ConsumedAttempt::Use(attempt) ==> input == Ok(Some((attempt, false))) || (actor_route && input == Ok(Some((attempt, true))))) && (account matches ConsumedAttempt::Use(attempt) && attempt == 17) && (actor matches ConsumedAttempt::Use(attempt) && attempt == 41) && (wrong_route matches ConsumedAttempt::RefuseScope(attempt) && attempt == 41) && missing is Missing && (failed matches ConsumedAttempt::StoreError(error) && error == 9)); // checks login_callback_consumed_rule with login_callback_code_client::check_consumed_attempt in sign_in_boundary::callback_checks_route_after_consumption
}


pub fn check_callback_registration(admission: Result<RegistrationDecision, u64>) {
    let actual = select_callback_registration(admission);
    let admitted = select_callback_registration::<u64>(Ok(RegistrationDecision::Admitted));
    let retained = select_callback_registration::<u64>(Ok(RegistrationDecision::Existing));
    let closed = select_callback_registration::<u64>(Ok(RegistrationDecision::Closed));
    let failed = select_callback_registration(Err(19u64));
    assert((actual is Proceed <==> admission == Ok(RegistrationDecision::Admitted) || admission == Ok(RegistrationDecision::Existing)) && admitted is Proceed && retained is Proceed && closed is Closed && (failed matches CallbackRegistration::Failed(error) && error == 19)); // checks login_callback_registration_rule with login_callback_code_client::check_callback_registration in sign_in_boundary::callback_credit_admission_keeps_existing_owners
}


pub fn check_callback_release(completion: Result<(), u64>, target: Option<&str>, time: Option<u64>) {
    let released = callback_release(completion, target, time);
    let success = callback_release::<_, u64>(Ok(()), Some("/usage"), Some(17u64));
    let failed = callback_release(Err(23u64), Some("/usage"), Some(17u64));
    let silent = callback_release::<u64, u64>(Ok(()), None, None);
    assert((released matches Some((destination, start)) ==> completion is Ok && start == time && (target matches Some(original) ==> destination@ == original@)) && (success matches Some((destination, start)) && destination@ == "/usage"@ && start == Some(17u64)) && failed is None && (silent matches Some((destination, start)) && destination@ == "/"@ && start is None)); // checks login_callback_release_rule with login_callback_code_client::check_callback_release in sign_in_boundary::callback_releases_only_the_successful_attempt
}

pub fn check_callback_token(decoded: Result<CallbackToken, u64>) {
    let actual = select_callback_token(decoded);
    let accepted = select_callback_token::<u64>(Ok(CallbackToken {
        access_token: " access ".to_owned(),
        refresh_token: Some(" refresh ".to_owned()),
        expires_in: Some(17),
    }));
    let whitespace = select_callback_token::<u64>(Ok(CallbackToken {
        access_token: "\u{2003}".to_owned(),
        refresh_token: Some("refresh".to_owned()),
        expires_in: Some(17),
    }));
    let failed = select_callback_token::<u64>(Err(23));
    proof {
        reveal_strlit(" access ");
        reveal_strlit("\u{2003}");
        assert(" access "@[1] == 'a' && !'a'.is_whitespace());
        assert("\u{2003}"@.len() == 1 && "\u{2003}"@[0] == '\u{2003}' && '\u{2003}'.is_whitespace());
    }
    assert((actual matches Some(token) ==> (decoded matches Ok(original) && token.access_token@ == original.access_token@ && token.refresh_token == original.refresh_token && token.expires_in == original.expires_in)) && (accepted matches Some(token) && token.access_token@ == " access "@ && (token.refresh_token matches Some(refresh) && refresh@ == " refresh "@) && token.expires_in == Some(17)) && whitespace is None && failed is None); // checks login_callback_token_rule with login_callback_code_client::check_callback_token in sign_in_boundary::callback_token_keeps_exact_fields_and_refuses_invalid_responses
}

pub fn check_callback_persistence(stage: CallbackPersistenceStage, write: Result<(), u64>) {
    use CallbackPersistenceRefusal::*;
    use CallbackPersistenceStage::*;

    let observed = callback_persistence_refusal(stage, write);
    let audit_pass = callback_persistence_refusal::<u64>(Audit, Ok(()));
    let subject_pass = callback_persistence_refusal::<u64>(Subject, Ok(()));
    let audit_fail = callback_persistence_refusal(Audit, Err(23u64));
    let subject_fail = callback_persistence_refusal(Subject, Err(41u64));
    assert((observed matches Some(SubjectWriteFailed(error)) ==> stage is Subject && write == Err(error)) && (observed == Some(AuditUnavailable) <==> (stage is Audit && write is Err)) && audit_pass is None && subject_pass is None && audit_fail == Some(AuditUnavailable) && subject_fail == Some(SubjectWriteFailed(41))); // checks login_callback_persistence_rule with login_callback_code_client::check_callback_persistence in sign_in_boundary::callback_persistence_keeps_stage_specific_refusals
}

pub fn check_callback_provider_code(stage: CallbackProviderStage) {
    use CallbackProviderStage::*;

    let actual = callback_provider_failure_code(stage);
    let discovery = callback_provider_failure_code(Discovery);
    let exchange = callback_provider_failure_code(Exchange);
    let identity = callback_provider_failure_code(Identity);
    assert((stage is Discovery ==> actual@ == "identity_discovery_failed"@) && discovery@ == "identity_discovery_failed"@ && exchange@ == "identity_token_exchange_failed"@ && identity@ == "identity_resolution_failed"@); // checks callback_provider_code_rule with login_callback_code_client::check_callback_provider_code in sign_in_boundary::callback_provider_failures_keep_the_original_stage_and_error
}

pub fn check_callback_provider_read(observed: Result<u64, u64>) {
    use CallbackProviderStage::*;

    let actual = observe_callback_provider(Identity, observed);
    let success = observe_callback_provider::<u64, u64>(Discovery, Ok(31));
    let failed = observe_callback_provider::<u64, u64>(Exchange, Err(41));
    assert((actual matches Err((code, error)) ==> code@ == "identity_resolution_failed"@ && observed == Err(error)) && (actual matches Ok(value) ==> observed == Ok(value)) && success == Ok(31) && (failed matches Err((code, error)) && code@ == "identity_token_exchange_failed"@ && error == 41)); // checks callback_provider_read_rule with login_callback_code_client::check_callback_provider_read in sign_in_boundary::callback_provider_failures_keep_the_original_stage_and_error
}

pub fn check_callback_start(plan: ExplicitStart<u64>, derived: Option<u64>, epoch: u64) {
    use ExplicitStart::*;

    let actual = observe_callback_start(plan, derived, epoch);
    let silent = observe_callback_start(Silent, Some(2u64), 0);
    let stored = observe_callback_start(Stored(7u64), Some(2), 0);
    let legacy = observe_callback_start(FromExpiry, Some(2u64), 0);
    let defaulted = observe_callback_start(FromExpiry, None, 1u64);
    assert((plan matches Stored(time) ==> actual == Some(time)) && silent is None && stored == Some(7) && legacy == Some(2) && defaulted == Some(1)); // checks callback_start_observation_rule with login_callback_code_client::check_callback_start in sign_in_boundary::callback_uses_stored_or_derived_start_only_for_explicit_sign_in
}

}
