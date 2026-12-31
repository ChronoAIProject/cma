use cma_codex_acp::{
    account_status, credential_mode, has_method_segment, login_declined, login_method, login_outcome,
    matches_method_segment,
    select_login_field, should_fetch_account, AccountStatus, CredentialMode, LoginMethod,
};
use vstd::prelude::*;
use cma_codex_acp::segment_at;

verus! {

pub fn credentials_are_bound_to_the_previous_account() {
    proof! {
        reveal_strlit("token");
        reveal_strlit("account-a");
        reveal_strlit("account-b");
        reveal_strlit("");
    }
    let warm = credential_mode(Some("warm"), false, None, None, None);
    let refresh_warm = credential_mode(Some("warm"), true, None, None, None);
    let pinned_warm = credential_mode(Some("warm"), false, Some("account-a"), None, None);
    let matching = credential_mode(Some("subscription"), true, Some("account-a"), Some("token"), Some("account-a"));
    let foreign = credential_mode(Some("subscription"), true, Some("account-a"), Some("token"), Some("account-b"));
    let empty = credential_mode(Some("subscription"), true, None, Some(""), Some("account-a"));
    assert(warm is Warm && refresh_warm is Refuse && pinned_warm is Refuse && matching is Subscription && foreign is Refuse && empty is Refuse); // checks credential_mode_rule as credential-mode with auth::credentials_are_bound_to_the_previous_account in credentials_are_bound_to_the_previous_account
}

pub fn completed_login_retains_the_supplied_error() {
    let success = login_outcome(Some(true), Some("supplied"));
    let failure = login_outcome(Some(false), Some("supplied"));
    let missing = login_outcome(None, None);
    assert(success is Ok && (failure matches Err(text) && text@ == "supplied"@) && (missing matches Err(text) && text@ == "Authentication failed"@)); // checks login_outcome_rule as login-outcome with auth::completed_login_retains_the_supplied_error in login_outcome_and_method_keep_protocol_precedence
}

pub fn login_elicitation_refuses_exactly_decline() {
    let declined = login_declined(Some("decline"));
    let accepted = login_declined(Some("accept"));
    let missing = login_declined(None);
    assert(declined && !accepted && !missing); // checks login_declined_rule as login-declined with auth::login_elicitation_refuses_exactly_decline in login_outcome_and_method_keep_protocol_precedence
}

pub fn account_status_preserves_provider_labels() {
    let chat = account_status(Some("chatgpt"));
    let api = account_status(Some("apiKey"));
    let unknown = account_status(Some("ApiKey"));
    let absent = account_status(None);
    assert(chat is ChatGpt && api is ApiKey && unknown is Unauthenticated && absent is Unauthenticated); // checks account_status_rule as account-status with auth::account_status_preserves_provider_labels in account_cache_and_status_use_the_observed_kind
    let fetched = should_fetch_account(true);
    let unseen = should_fetch_account(false);
    assert(!fetched && unseen); // checks fetch_account_rule as fetch-account with auth::account_status_preserves_provider_labels in account_cache_and_status_use_the_observed_kind
}

pub fn login_precedence_is_based_on_field_presence() {
    let first = select_login_field(Some(0), Some(1), Some(2));
    let second = select_login_field(None, Some(1), Some(2));
    let fallback = select_login_field(None, None, Some(2));
    let missing = select_login_field::<u8>(None, None, None);
    assert(first == Some(0) && second == Some(1) && fallback == Some(2) && missing.is_none()); // checks select_login_field_rule as login-field with auth::login_precedence_is_based_on_field_presence in login_outcome_and_method_keep_protocol_precedence
}

pub fn device_precedes_oauth() {
    let device_id = [b'c', b'h', b'a', b't', b'g', b'p', b't', b'-', b'd', b'e', b'v', b'i', b'c', b'e'];
    proof! {
        let device_bytes = seq![b'd', b'e', b'v', b'i', b'c', b'e'];
        assert(segment_at(device_id@, device_bytes, 8));
    }
    let device = login_method(Some(&device_id));
    let missing = login_method(None);
    assert(device is DeviceCode && missing is Missing); // checks login_method_rule as login-method with auth::device_precedes_oauth in login_outcome_and_method_keep_protocol_precedence

}

pub fn login_segment_keeps_the_last_start_and_checks_bounds() {
    let text = [b'a', b'b', b'c'];
    let needle = [b'b', b'c'];
    let found = has_method_segment(&text, &needle);
    let absent = [b'c', b'b'];
    let missing = has_method_segment(&text, &absent);
    proof! {
        assert(segment_at(text@, needle@, 1));
        assert forall |start: int| 0 <= start && start + absent@.len() <= text@.len()
            implies !(#[trigger] segment_at(text@, absent@, start)) by {
            assert(start == 0 || start == 1);
        };
    }
    assert(found && !missing); // checks login_segment_search_rule as login-segment-search with auth::login_segment_keeps_the_last_start_and_checks_bounds in login_segment_checks_exact_positions
    let last = matches_method_segment(&text, &needle, 1);
    let wrong = matches_method_segment(&text, &needle, 0);
    let past = matches_method_segment(&text, &needle, 2);
    assert(last && !wrong && !past); // checks login_segment_start_rule as login-segment-start with auth::login_segment_keeps_the_last_start_and_checks_bounds in login_segment_checks_exact_positions
}

}
