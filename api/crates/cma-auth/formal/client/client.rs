use cma_auth::rules::*;
use vstd::{prelude::*, string::StringSliceAdditionalSpecFns};

verus! {

spec fn has_non_identifier_byte(bytes: Seq<u8>) -> bool {
    exists |i: int| 0 <= i < bytes.len() && {
        let byte = #[trigger] bytes[i];
        byte < 45 || byte == 47 || (58 <= byte <= 64) || (91 <= byte <= 94)
            || byte == 96 || byte > 122
    }
}

pub fn check_counter(value: u64) {
    let counter = increment_auth_counter(value);
    assert(counter.is_some() == (value < 9_223_372_036_854_775_807)); // checks auth_counter_rule with check_counter in stored_authority_counters_fit_a_signed_bson_integer
    assert(counter.is_some() ==> counter->Some_0 as int == value as int + 1);
}

pub fn check_browser_expiry(remaining: Option<u128>) {
    let live = browser_expiry_is_live(remaining);
    proof {
        if remaining.is_some() && remaining != Some(0u128) {
            let nanos = remaining->Some_0;
            assert(remaining == Some(nanos) && nanos > 0);
            assert(exists |nanos: u128| remaining == Some(nanos) && nanos > 0);
        }
    }
    assert(live == (remaining.is_some() && remaining != Some(0u128))); // checks browser_expiry_rule with check_browser_expiry in browser_logins_expire_at_the_deadline
}

pub fn check_provider_key_id(value: &str) {
    let accepted = valid_provider_key_id(value);
    let ghost bytes = value.spec_bytes();
    assert(accepted == (bytes.len() > 0 && bytes.len() < 257 && !has_non_identifier_byte(bytes))); // checks provider_key_id_rule with check_provider_key_id in provider_key_identifiers_follow_the_ascii_alphabet_and_byte_limit
}

pub fn check_identifier_bytes(value: &str) {
    let accepted = valid_identifier_bytes(value);
    assert(accepted == !has_non_identifier_byte(value.spec_bytes())); // checks identifier_bytes_rule with check_identifier_bytes in identifier_alphabet_has_no_length_condition
}

pub fn check_identifier_byte() {
    assert(identifier_byte_rule(b'.')); // checks identifier_byte_rule with check_identifier_byte in identifier_alphabet_has_no_length_condition closure of rules::valid_identifier_bytes
    assert(!identifier_byte_rule(b'/'));
}

pub fn check_issued_token(value: &str) {
    let accepted = is_issued_token_format(value);
    let ghost bytes = value.spec_bytes();
    let ghost every_byte_is_hex = forall |i: int| 0 <= i < bytes.len() ==> {
        let b = #[trigger] bytes[i];
        (48 <= b && b < 58) || (65 <= b && b < 71) || (97 <= b && b < 103)
    };
    assert(accepted == (bytes.len() == 64 && every_byte_is_hex)); // checks issued_token_rule with check_issued_token in issued_token_shape_requires_sixty_four_hex_bytes
    let ghost at_limit = Seq::new(64, |_: int| b'A');
    assert(issued_token_rule(at_limit));
    let ghost too_short = Seq::new(63, |_: int| b'A');
    assert(!issued_token_rule(too_short));
}

pub fn check_token_byte() {
    assert(token_byte_rule(b'F')); // checks token_byte_rule with check_token_byte in issued_token_shape_requires_sixty_four_hex_bytes closure of rules::is_issued_token_format
    assert(!token_byte_rule(b'G'));
}

pub fn check_redirect_segment(value: &str) {
    let accepted = opaque_path_segment(value);
    let ghost bytes = value.spec_bytes();
    let ghost disallowed = exists |i: int| 0 <= i < bytes.len()
        && !redirect_byte_rule(#[trigger] bytes[i]);
    assert(accepted == (bytes.len() > 0 && !(bytes =~= seq![46u8]) && !(bytes =~= seq![46u8, 46u8]) && !disallowed)); // checks redirect_segment_rule with check_redirect_segment in redirect_segments_are_nonempty_opaque_names
    let ghost unreserved = seq![b'~'];
    proof {
        assert(unreserved[0] == b'~');
        assert forall |i: int| 0 <= i < unreserved.len() implies redirect_byte_rule(#[trigger] unreserved[i]) by {}
    }
    assert(redirect_segment_rule(unreserved));
    assert(!redirect_segment_rule(seq![]));
    assert(!redirect_segment_rule(seq![b'.']));
    assert(!redirect_segment_rule(seq![b'.', b'.']));
}

pub fn check_redirect_byte() {
    assert(redirect_byte_rule(b'~')); // checks redirect_byte_rule with check_redirect_byte in redirect_segments_are_nonempty_opaque_names closure of rules::opaque_path_segment
    assert(!redirect_byte_rule(b'/'));
}

pub fn check_confirmation_budget(value: u8) {
    let allowed = confirmation_budget_available(value);
    assert(allowed == (value <= 4)); // checks confirmation_budget_rule with check_confirmation_budget in fifth_failed_confirmation_exhausts_the_budget
}

pub fn check_worker_permissions(audit: bool, write: bool, bindings: bool, records: bool) {
    let allowed = worker_permissions_allow(audit, write, bindings, records);
    assert(!allowed == (!bindings || !records || (audit && !write))); // checks worker_permission_rule with check_worker_permissions in worker_requires_both_capabilities_and_audit_write_requires_its_permission
}

pub fn check_browser_origin(origin: Option<&str>, extra_header: bool, configured: &[String]) {
    let accepted = browser_origin_is_allowed(origin, extra_header, configured);
    let ghost absent = match origin {
        None => true,
        Some(origin) => forall |i: int| 0 <= i < configured@.len()
            ==> !(#[trigger] configured@[i]@ =~= origin@),
    };
    assert(!accepted == (extra_header || absent)); // checks browser_origin_rule with check_browser_origin in browser_origin_must_be_single_and_exactly_configured
}

pub fn check_origin_name(origin: &str, candidate: &String) {
    assert(origin_name_rule(origin, candidate) == (origin@ == candidate@)); // checks origin_name_rule with check_origin_name in browser_origin_must_be_single_and_exactly_configured closure of rules::browser_origin_is_allowed
}

pub fn check_bearer_expiry(expiry: Option<(u64, u32)>) {
    let accepted = bearer_expiry_is_storable(expiry);
    let ghost refused = expiry.is_some() && {
        let (seconds, nanos) = expiry->Some_0;
        seconds == 0 || nanos != 0 || seconds >= 9_223_372_036_854_776
    };
    assert(!accepted == refused); // checks bearer_expiry_rule with check_bearer_expiry in bearer_custody_accepts_only_representable_whole_second_expiry
}

pub fn check_proxy_grant_lengths(
    issuer: usize,
    service: usize,
    assertion: usize,
    subject: usize,
    incarnation: usize,
) {
    let accepted = proxy_grant_lengths_are_valid(issuer, service, assertion, subject, incarnation);
    let ghost rejected =
        issuer == 0 || service == 0 || assertion == 0 || subject == 0 || incarnation == 0
        || issuer > 2048 || service > 256 || assertion > 256 || subject > 256 || incarnation > 256;
    assert(!accepted == rejected); // checks proxy_grant_length_rule with check_proxy_grant_lengths in proxy_grants_validate_stored_field_bounds_and_identity
}

}

use cma_auth::auth::{
    audit_grant_rule, has_required_grant, required_audit_grant, required_grant_present,
};

verus! {

pub fn check_audit_writer_scope(audit: bool) {
    let required = required_audit_grant(audit);
    assert(required.is_some() == audit); // checks audit_grant_rule as audit-writer-scope with check_audit_writer_scope in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
    assert(audit ==> required.unwrap()@ == "cma:gateway:audit:write"@);
}

proof fn pin_audit_writer_scope() {
    assert(audit_grant_rule(true, Some("cma:gateway:audit:write")));
    assert(!audit_grant_rule(true, None));
    assert(audit_grant_rule(false, None));
    assert(!audit_grant_rule(false, Some("cma:gateway:audit:write")));
}

}

verus! {

pub fn check_required_grant() {
    proof {
        reveal_strlit("record");
        reveal_strlit("record ");
        reveal_strlit("record  ");
        reveal_strlit("Record");
    }
    let empty: [String; 0] = [];
    let names = ["record ".to_owned(), "Record".to_owned(), "record".to_owned()];

    let unrestricted = has_required_grant(&empty, None);
    let missing = has_required_grant(&empty, Some("record"));
    let first = has_required_grant(&names, Some("record "));
    let middle = has_required_grant(&names, Some("Record"));
    let third = has_required_grant(&names, Some("record"));
    let longer = has_required_grant(&names, Some("record  "));
    assert(unrestricted && !missing && first && middle && third && !longer); // checks required_grant_present as exact-required-grant with check_required_grant in audit_writer::audit_writer_requires_an_exact_grant_in_addition_to_both_capabilities
}

proof fn pin_required_grant_literals() {
    assert(required_grant_present(Seq::<String>::empty(), None, true));
    assert(!required_grant_present(Seq::<String>::empty(), Some("record"), true));
    assert(required_grant_present(Seq::<String>::empty(), Some("record"), false));
}

}
