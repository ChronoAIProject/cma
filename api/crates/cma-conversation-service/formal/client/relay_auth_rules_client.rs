use cma_conversation_service::relay_auth_rules::*;
use vstd::prelude::*;

verus! {


pub fn proof_keeps_the_exact_lifetime() {
    let ordinary = relay_proof_expiry(29);
    let overflow = relay_proof_expiry(u64::MAX);
    assert(ordinary == Some(39) && overflow == None); // checks relay_proof_expiry_rule with proof_keeps_the_exact_lifetime in relay_auth_rules::proof_keeps_the_exact_lifetime
}

pub fn proof_expiry_is_exclusive_with_a_ten_second_horizon() {
    let first = relay_proof_fresh::<u8>(Ok(29), 30);
    let last = relay_proof_fresh::<u8>(Ok(29), 39);
    let expired = relay_proof_fresh::<u8>(Ok(29), 29);
    let future = relay_proof_fresh::<u8>(Ok(29), 40);
    let clock_error = relay_proof_fresh(Err(7u8), 30);
    assert(first && last && !expired && !future && !clock_error); // checks relay_proof_fresh_rule with proof_expiry_is_exclusive_with_a_ten_second_horizon in relay_auth_rules::proof_expiry_is_exclusive_with_a_ten_second_horizon
}

pub fn nonce_retention_uses_the_original_exclusive_expiry() {
    let future = relay_keep_nonce(4, 5);
    let expired = relay_keep_nonce(4, 4);
    assert(future && !expired); // checks relay_keep_nonce_rule with nonce_retention_uses_the_original_exclusive_expiry in relay_auth_rules::nonce_retention_uses_the_original_exclusive_expiry
}

pub fn a_full_table_or_retained_nonce_is_refused() {
    let room = relay_admit_nonce(8191, Some(false));
    let full = relay_admit_nonce(8192, None);
    let replayed = relay_admit_nonce(1, Some(true));
    let check = relay_admit_nonce(8191, None);
    assert(room == NonceAdmission::Accept && full == NonceAdmission::Full && replayed == NonceAdmission::Replay && check == NonceAdmission::CheckRetained); // checks relay_admit_nonce_rule with a_full_table_or_retained_nonce_is_refused in relay_auth_rules::a_full_table_or_retained_nonce_is_refused
}

pub fn only_one_receipt_may_be_used() {
    let one = relay_unique_receipt(1);
    let missing = relay_unique_receipt(0);
    let duplicate = relay_unique_receipt(2);
    assert(one && !missing && !duplicate); // checks relay_unique_receipt_rule with only_one_receipt_may_be_used in relay_auth_rules::only_one_receipt_may_be_used
}

pub fn only_one_exact_default_accept_is_ignored() {
    let default = relay_ignore_default_accept("accept", 1, Some(&[42u8, 47u8, 42u8]));
    let duplicated = relay_ignore_default_accept("accept", 2, Some(&[42u8, 47u8, 42u8]));
    let wrong_name = relay_ignore_default_accept("origin", 1, Some(&[42u8, 47u8, 42u8]));
    let explicit = relay_ignore_default_accept("accept", 1, Some(&[42u8, 47u8, 120u8]));
    proof { reveal_strlit("accept"); reveal_strlit("origin"); }
    assert(default && !duplicated && !wrong_name && !explicit); // checks relay_ignore_default_accept_rule with only_one_exact_default_accept_is_ignored in relay_auth_rules::only_one_exact_default_accept_is_ignored
}

pub fn the_nonce_uses_the_first_reached_route() {
    let read = relay_nonce_plan(true, Some(true), true, Some(true));
    let wait = relay_nonce_plan(false, None, true, Some(true));
    let settings = relay_nonce_plan(false, Some(true), true, Some(true));
    let write = relay_nonce_plan(false, Some(false), true, Some(true));
    let disabled = relay_nonce_plan(false, Some(false), false, Some(true));
    let consult = relay_nonce_plan(false, Some(false), true, None);
    assert(read == RelayNoncePlan::FileRead && wait == RelayNoncePlan::CheckSettings && settings == RelayNoncePlan::Settings && write == RelayNoncePlan::FileWrite && disabled == RelayNoncePlan::Ordinary && consult == RelayNoncePlan::CheckWrite); // checks relay_nonce_plan_rule with the_nonce_uses_the_first_reached_route in relay_auth_rules::the_nonce_uses_the_first_reached_route
}

pub fn prefix_must_start_at_the_first_byte() {
    let starts = relay_nonce_prefix(&[102u8, 105, 108, 101, 58, 49], &[102u8, 105, 108, 101, 58]);
    let inside = relay_nonce_prefix(&[120u8, 102, 105, 108, 101, 58], &[102u8, 105, 108, 101, 58]);
    let truncated = relay_nonce_prefix(&[102u8, 105, 108, 101], &[102u8, 105, 108, 101, 58]);
    assert(starts && !inside && !truncated); // checks relay_nonce_prefix_rule with prefix_must_start_at_the_first_byte in relay_auth_rules::prefix_must_start_at_the_first_byte
}

pub fn normalization_keeps_the_exact_original_id() {
    let supplied = relay_request_id(Some(113u64));
    let missing = relay_request_id::<u64>(None);
    assert(supplied == RelayRequestId::Keep(113u64) && missing == RelayRequestId::Generate); // checks relay_request_id_rule with normalization_keeps_the_exact_original_id in relay_auth_rules::normalization_keeps_the_exact_original_id
}

}
