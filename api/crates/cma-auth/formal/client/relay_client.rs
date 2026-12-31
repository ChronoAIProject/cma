use cma_auth::rules::{relay_credential_text_matches, relay_peer_target_matches, relay_peer_digest_matches, relay_peer_version_allowed, relay_verification_key_matches, RelayVerificationKey, relay_ingress_recent, relay_peer_claim_horizon, relay_peer_remaining, relay_target_matches};
use vstd::prelude::*;

verus! {

pub fn check_relay_target(method: &str, digest: &[u8; 32], other: &[u8; 32]) {
    let absent = relay_target_matches(None, method, digest);
    let exact = relay_target_matches(Some((method, digest)), method, digest);
    let wrong_target = relay_target_matches(Some((method, other)), method, digest);
    let wrong_method = relay_target_matches(Some(("GET", digest)), "POST", digest);
    proof {
        reveal_strlit("GET");
        reveal_strlit("POST");
    }
    assert(!absent && exact && !wrong_method
        && (wrong_target <==> digest@ == other@)); // checks relay_target_matches_rule with relay_client::check_relay_target in relay::target_requires_the_exact_method_and_digest
}

pub fn check_relay_ingress_age(elapsed: u128, limit: u128) {
    let recent = relay_ingress_recent(elapsed, limit);
    let before = relay_ingress_recent(9, 10);
    let equal = relay_ingress_recent(10, 10);
    assert((recent <==> elapsed < limit) && before && !equal); // checks relay_ingress_age_rule with relay_client::check_relay_ingress_age in relay::ingress_and_peer_expiry_keep_their_distinct_edges
}

pub fn check_relay_peer_remaining(observed: Option<u128>) {
    let result = relay_peer_remaining(observed);
    let missing = relay_peer_remaining(None);
    let zero = relay_peer_remaining(Some(0));
    let edge = relay_peer_remaining(Some(9_000_000_000));
    let over = relay_peer_remaining(Some(9_000_000_001));
    assert((result matches Some(nanos) ==> observed == Some(nanos as u128))
        && missing is None && zero is None && edge == Some(9_000_000_000u64)
        && over is None); // checks relay_peer_remaining_rule with relay_client::check_relay_peer_remaining in relay::ingress_and_peer_expiry_keep_their_distinct_edges
}


pub fn check_peer_claim_horizon(verification: u128, login: u128, token: u128) {
    let output = relay_peer_claim_horizon(Some(verification), Some(login), Some(token));
    let short_login = relay_peer_claim_horizon(Some(9), Some(3), Some(5));
    let absent_login = relay_peer_claim_horizon(Some(9), None, Some(5));
    let zero_token = relay_peer_claim_horizon(Some(9), Some(3), Some(0));
    let cap = relay_peer_claim_horizon(Some(u128::MAX), Some(u128::MAX), Some(u128::MAX));
    assert((output matches Some(nanos) ==> nanos <= verification && nanos <= login && nanos <= token)
        && short_login == Some(3u64) && absent_login is None && zero_token is None
        && cap == Some(9_000_000_000u64)); // checks relay_peer_claim_horizon_rule with relay_client::check_peer_claim_horizon in relay::peer_claim_uses_the_shortest_live_horizon
}


pub fn check_relay_verification(subject: &str, digest: &[u8; 32]) {
    let original = RelayVerificationKey {
        subject, incarnation: "incarnation", generation: 2, access: digest, expires: Ok(9u128),
    };
    let different_incarnation = RelayVerificationKey { incarnation: "other", ..original };
    let changed_clock = RelayVerificationKey { expires: Err(9u128), ..original };
    let exact = relay_verification_key_matches(subject, &original, &original);
    let replaced = relay_verification_key_matches(subject, &different_incarnation, &original);
    let clock = relay_verification_key_matches(subject, &changed_clock, &original);
    proof {
        reveal_strlit("incarnation");
        reveal_strlit("other");
    }
    assert(exact && !replaced && !clock); // checks relay_verification_key_rule with relay_client::check_relay_verification in relay::reuse_requires_the_exact_current_verification_key
}


pub fn check_relay_wire(version: u8, provider: bool) {
    let accepted = relay_peer_version_allowed(version, provider);
    let exact = relay_peer_version_allowed(1, true);
    let wrong_version = relay_peer_version_allowed(2, true);
    let non_provider = relay_peer_version_allowed(1, false);
    assert((accepted ==> version == 1 && provider) && exact && !wrong_version && !non_provider); // checks relay_peer_wire_rule with relay_client::check_relay_wire in relay::peer_setup_requires_version_one_and_the_retained_cookie
}

pub fn check_peer_cookie(expected: &[u8; 32], other: &[u8; 32]) {
    let absent = relay_peer_digest_matches(expected, None);
    let exact = relay_peer_digest_matches(expected, Some(expected));
    let mismatch = relay_peer_digest_matches(expected, Some(other));
    assert(!absent && exact && (mismatch <==> expected@ =~= other@)); // checks relay_peer_cookie_rule with relay_client::check_peer_cookie in relay::peer_setup_requires_version_one_and_the_retained_cookie
}


pub fn check_peer_target(digest: &[u8; 32]) {
    let read = relay_peer_target_matches(Some(("GET", digest)), "GET", digest);
    let write = relay_peer_target_matches(Some(("PATCH", digest)), "PATCH", digest);
    let unbound = relay_peer_target_matches(None, "GET", digest);
    proof {
        reveal_strlit("GET");
        reveal_strlit("PATCH");
    }
    assert(read && !write && !unbound); // checks relay_peer_target_rule with relay_client::check_peer_target in relay::peer_claim_target_requires_an_exact_get
}


pub fn check_relay_credential_text(original: &str, other: &str) {
    let exact = relay_credential_text_matches(Some(original), Some(original));
    let mismatch = relay_credential_text_matches(Some(original), Some(other));
    let absent = relay_credential_text_matches(None, None);
    let missing = relay_credential_text_matches(Some(original), None);
    let added = relay_credential_text_matches(None, Some(original));
    assert(exact && absent && !missing && !added && (mismatch <==> original@ =~= other@)); // checks relay_credential_text_rule with relay_client::check_relay_credential_text in relay::credential_reuse_requires_the_exact_original_value
}

}
