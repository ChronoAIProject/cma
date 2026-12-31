use cma_sandbox_domain::binding::authority_rules::{
    binding_credential_bytes_valid, binding_generation_is_current,
    binding_preparation_is_current, binding_preparation_window_valid,
};
use vstd::prelude::*;

verus! {

pub fn check_binding_generation_submission(current: u64, expected: Option<u64>, guarded: bool) {
    let admitted = binding_generation_is_current(current, expected, guarded);
    assert(admitted && guarded ==> expected == Some(current)); // checks binding_generation_submission_rule with binding_authority_client::check_binding_generation_submission in binding_authority::binding_authority_checks_exact_input_and_time
    let old = binding_generation_is_current(7, None, false);
    let new = binding_generation_is_current(7, None, true);
    let stale = binding_generation_is_current(7, Some(6), false);
    assert(old && !new && !stale);
}

pub fn check_binding_credential_bytes(bytes: &[u8]) {
    let accepted = binding_credential_bytes_valid(bytes);
    assert(accepted ==> 1 <= bytes.len() <= 4096); // checks binding_credential_bytes_rule with binding_authority_client::check_binding_credential_bytes in binding_authority::binding_authority_checks_exact_input_and_time
    let allowed = binding_credential_bytes_valid(&[b'a']);
    let refused = binding_credential_bytes_valid(&[b' ']);
    assert(allowed && !refused);
}

pub fn check_binding_preparation_window(start: i64, end: i64) {
    let accepted = binding_preparation_window_valid(start, end);
    assert(accepted ==> end as int - start as int <= 604800); // checks binding_preparation_window_rule with binding_authority_client::check_binding_preparation_window in binding_authority::binding_authority_checks_exact_input_and_time
    let week = binding_preparation_window_valid(1, 604801);
    let over = binding_preparation_window_valid(1, 604802);
    let reversed = binding_preparation_window_valid(2, 1);
    assert(week && !over && !reversed);
}

pub fn check_binding_preparation_current(start: i64, end: i64, now: i64) {
    let accepted = binding_preparation_is_current(start, end, now);
    assert(accepted ==> now < end); // checks binding_preparation_current_rule with binding_authority_client::check_binding_preparation_current in binding_authority::binding_authority_checks_exact_input_and_time
    let first = binding_preparation_is_current(1, 3, 1);
    let expiry = binding_preparation_is_current(1, 3, 3);
    assert(first && !expiry);
}

}
