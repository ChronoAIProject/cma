use cma_sandbox_adapter::hosted_subscription_policy::*;
use vstd::prelude::*;

verus! {

pub fn account(previous: Option<usize>) {
    let actual = subscription_account_allowed(previous);
    let absent = subscription_account_allowed(None);
    let max = subscription_account_allowed(Some(256));
    let empty = subscription_account_allowed(Some(0));
    let excess = subscription_account_allowed(Some(257));
    assert(actual == (match previous { Some(n) => 1 <= n <= 256, None => true }) && absent && max && !empty && !excess); // checks subscription_account_rule with subscription_policy::account in subscription_policy::exact_account_and_warm_boundaries
}

pub fn warm(refresh: bool, previous: bool) {
    let actual = subscription_warm_allowed(refresh, previous);
    let warm = subscription_warm_allowed(false,false);
    let refreshed = subscription_warm_allowed(true,false);
    let retained = subscription_warm_allowed(false,true);
    assert(actual == (!refresh && !previous) && warm && !refreshed && !retained); // checks subscription_warm_rule with subscription_policy::warm in subscription_policy::exact_account_and_warm_boundaries
}


pub fn check_subscription_deferred_login(pinned: bool, legacy: bool) {
    let actual = subscription_deferred_login(pinned, legacy);
    let yes = subscription_deferred_login(true,true); let no = subscription_deferred_login(true,false); let unpinned = subscription_deferred_login(false,true);
    assert(actual == (pinned && legacy) && yes && !no && !unpinned); // checks subscription_deferred_login_rule with subscription_policy::check_subscription_deferred_login in subscription_policy::subscription_deferred_login_boundaries
}


pub fn check_subscription_login_credential_allowed(value: Option<(usize, usize)>) {
    let actual = subscription_login_credential_allowed(value);
    let yes = subscription_login_credential_allowed(Some((1,1))); let none = subscription_login_credential_allowed(None); let no = subscription_login_credential_allowed(Some((1,0))); let empty = subscription_login_credential_allowed(Some((0,1)));
    assert(actual == (match value { Some((token, account)) => token != 0 && account != 0, None => false }) && yes && !none && !no && !empty); // checks subscription_login_credential_allowed_rule with subscription_policy::check_subscription_login_credential_allowed in subscription_policy::subscription_login_credential_allowed_boundaries
}


pub fn check_subscription_login_reply_allowed(error: bool, object: Option<bool>) {
    let actual = subscription_login_reply_allowed(error, object);
    let yes = subscription_login_reply_allowed(false,Some(true)); let no = subscription_login_reply_allowed(true,Some(true)); let absent = subscription_login_reply_allowed(false,None);
    assert(actual == (!error && object == Some(true)) && yes && !no && !absent); // checks subscription_login_reply_allowed_rule with subscription_policy::check_subscription_login_reply_allowed in subscription_policy::subscription_login_reply_allowed_boundaries
}


pub fn check_subscription_binding_owned(binding: bool, source: Option<bool>) {
    let actual = subscription_binding_owned(binding, source);
    let yes = subscription_binding_owned(true,Some(true)); let no = subscription_binding_owned(true,Some(false)); let foreign = subscription_binding_owned(false,Some(true));
    assert(actual == (binding && source == Some(true)) && yes && !no && !foreign); // checks subscription_binding_owned_rule with subscription_policy::check_subscription_binding_owned in subscription_policy::subscription_binding_owned_boundaries
}


pub fn check_subscription_request_allowed(object: bool, call: Option<bool>) {
    let actual = subscription_request_allowed(object, call);
    let yes = subscription_request_allowed(true,Some(true)); let no = subscription_request_allowed(true,Some(false)); let malformed = subscription_request_allowed(false,Some(true));
    assert(actual == (object && call == Some(true)) && yes && !no && !malformed); // checks subscription_request_allowed_rule with subscription_policy::check_subscription_request_allowed in subscription_policy::subscription_request_allowed_boundaries
}

pub fn check_subscription_delivery(frame: Option<u64>) {
    let actual = subscription_delivery(frame);
    let present = subscription_delivery(Some(9u64));
    let absent = subscription_delivery(None::<u64>);
    let ghost matches_original = (match frame {
        Some(original) => actual == Ok(original),
        None => actual matches Err(refusal)
            && refusal.0 == -32001 && refusal.1@ == "Re-login with Codex subscription to continue"@,
    }) && present == Ok(9u64) && (absent matches Err(refusal)
        && refusal.0 == -32001 && refusal.1@ == "Re-login with Codex subscription to continue"@);
    assert(matches_original); // checks subscription_delivery_rule with subscription_policy::check_subscription_delivery in subscription_policy::delivery_preserves_the_reply_or_fixed_credential_refusal
}


pub fn check_subscription_legacy_lane(source: Result<u64, u64>) {
    let actual = subscription_legacy_lane(source);
    let legacy = subscription_legacy_lane(Ok::<u64, u64>(7));
    let admitted = subscription_legacy_lane(Err::<u64, u64>(9));
    let ghost matches_original = (match source {
        Ok(original) => actual == Ok(original),
        Err(_) => actual matches Err(reason)
            && reason@ == "admitted subscription binding requires an ownership policy"@,
    }) && legacy == Ok(7u64) && (admitted matches Err(reason)
        && reason@ == "admitted subscription binding requires an ownership policy"@);
    assert(matches_original); // checks subscription_legacy_lane_rule with subscription_policy::check_subscription_legacy_lane in subscription_policy::lanes_keep_the_original_source_and_refuse_otherwise
}

pub fn check_subscription_admitted_lane(source: Result<u64, u64>) {
    let actual = subscription_admitted_lane(source);
    let admitted = subscription_admitted_lane(Err::<u64, u64>(9));
    let legacy = subscription_admitted_lane(Ok::<u64, u64>(7));
    let ghost matches_original = (match source {
        Err(original) => actual == Ok(original),
        Ok(_) => actual matches Err(reason) && reason@ == "subscription binding ownership"@,
    }) && admitted == Ok(9u64) && (legacy matches Err(reason)
        && reason@ == "subscription binding ownership"@);
    assert(matches_original); // checks subscription_admitted_lane_rule with subscription_policy::check_subscription_admitted_lane in subscription_policy::lanes_keep_the_original_source_and_refuse_otherwise
}

pub fn check_subscription_custody(stage: SubscriptionCustody, owned: bool) {
    let actual = subscription_custody_refusal(stage, owned);
    let original = subscription_custody_refusal(SubscriptionCustody::Source, true);
    let source = subscription_custody_refusal(SubscriptionCustody::Source, false);
    let credential = subscription_custody_refusal(SubscriptionCustody::Credential, false);
    let ghost matches_original = (if owned { actual is None } else { match stage {
        SubscriptionCustody::Source => actual matches Some(reason)
            && reason@ == "subscription source ownership"@,
        SubscriptionCustody::Credential => actual matches Some(reason)
            && reason@ == "subscription result ownership"@,
    }}) && original is None
        && (source matches Some(reason) && reason@ == "subscription source ownership"@)
        && (credential matches Some(reason) && reason@ == "subscription result ownership"@);
    assert(matches_original); // checks subscription_custody_rule with subscription_policy::check_subscription_custody in subscription_policy::custody_refuses_at_the_original_phase
}

pub fn check_subscription_inputs(binding: Option<u64>, params: Option<u32>) {
    let actual = subscription_inputs(binding, params);
    let both = subscription_inputs(Some(7u64), Some(9u32));
    let missing_binding = subscription_inputs(None::<u64>, Some(9u32));
    let missing_params = subscription_inputs(Some(7u64), None::<u32>);
    let ghost matches_original = (match (binding, params) {
        (Some(original), Some(request)) => actual == Some((original, request)),
        _ => actual is None,
    }) && both == Some((7u64, 9u32)) && missing_binding is None && missing_params is None;
    assert(matches_original); // checks subscription_inputs_rule with subscription_policy::check_subscription_inputs in subscription_policy::inputs_and_refresh_keep_actual_observed_values
}

pub fn check_subscription_refresh(flag: Option<bool>) {
    let actual = subscription_refresh(flag);
    let yes = subscription_refresh(Some(true));
    let no = subscription_refresh(Some(false));
    let absent = subscription_refresh(None);
    assert(actual == (flag == Some(true)) && yes && !no && !absent); // checks subscription_refresh_rule with subscription_policy::check_subscription_refresh in subscription_policy::inputs_and_refresh_keep_actual_observed_values
}

}
