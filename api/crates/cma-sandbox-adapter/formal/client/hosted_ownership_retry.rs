use cma_sandbox_adapter::hosted_provider_ownership_retry_policy::*;
use vstd::prelude::*;

verus! {

pub fn headers(challenge: bool, status: Option<u16>) {
    let observed = challenge_headers_observed(challenge, status);
    let last = challenge_headers_observed(true, Some(299));
    let after = challenge_headers_observed(true, Some(300));
    let other = challenge_headers_observed(false, Some(200));
    let missing = challenge_headers_observed(true, None);
    assert(observed == (challenge && match status { Some(s) => 200 <= s <= 299, None => false }) && last && !after && !other && !missing); // checks challenge_headers_observed_rule with hosted_ownership_retry::headers in hosted_ownership_retry::challenge_retry_uses_only_initial_observed_status
}

pub fn retry(challenge: bool, failure: RetryFailure, status: Option<u16>, started: bool) {
    let actual = challenge_failure_retry(challenge, failure, status, started);
    let first = challenge_failure_retry(true, RetryFailure::HttpAuthRefused, Some(403), true);
    let unsent = challenge_failure_retry(true, RetryFailure::HttpAuthRefused, Some(403), false);
    let unauthorized = challenge_failure_retry(true, RetryFailure::HttpAuthRefused, Some(401), true);
    let confirm = challenge_failure_retry(false, RetryFailure::HttpAuthRefused, Some(403), true);
    let deadline = challenge_failure_retry(true, RetryFailure::Deadline, None, true);
    let last = challenge_failure_retry(true, RetryFailure::Deadline, Some(299), true);
    let after = challenge_failure_retry(true, RetryFailure::Deadline, Some(300), true);
    let ghost expected = started && challenge && match (failure, status) {
        (RetryFailure::Deadline, None | Some(200..=299)) => true,
        (RetryFailure::HttpAuthRefused, Some(403)) => true,
        _ => false,
    };
    assert(actual == expected && first && !unsent && !unauthorized && !confirm && deadline && last && !after); // checks challenge_failure_retry_rule with hosted_ownership_retry::retry in hosted_ownership_retry::challenge_retry_uses_only_initial_observed_status
}

pub fn refusal(protocol: u32, expected_protocol: u32, lease: u64, expected_lease: u64, nonce: bool) {
    let result = owner_challenge_refusal(protocol, expected_protocol, lease, expected_lease, nonce);
    let protocol_first = owner_challenge_refusal(1, 2, 3, 4, false);
    let lease_second = owner_challenge_refusal(2, 2, 3, 4, false);
    let malformed = owner_challenge_refusal(2, 2, 4, 4, false);
    let accepted = owner_challenge_refusal(2, 2, 4, 4, true);
    assert((match result { // checks owner_challenge_refusal_rule with hosted_ownership_retry::refusal in hosted_ownership_retry::challenge_refusal_keeps_protocol_lease_nonce_order
        None => protocol == expected_protocol && lease == expected_lease && nonce,
        Some(ChallengeRefusal::ProtocolMismatch) => protocol != expected_protocol,
        Some(ChallengeRefusal::LeaseMismatch) => protocol == expected_protocol && lease != expected_lease,
        Some(ChallengeRefusal::MalformedNonce) => protocol == expected_protocol && lease == expected_lease && !nonce,
    }) && protocol_first == Some(ChallengeRefusal::ProtocolMismatch) && lease_second == Some(ChallengeRefusal::LeaseMismatch) && malformed == Some(ChallengeRefusal::MalformedNonce) && accepted is None);
}

pub fn exchange(lease: Option<u64>, authority: Option<u64>, names_agent: bool) {
    let actual = select_receiver_exchange(lease, authority, names_agent);
    let protected = select_receiver_exchange(Some(5u64), Some(8u64), false);
    let unscoped = select_receiver_exchange(None::<u64>, None::<u64>, false);
    let refused = select_receiver_exchange(None::<u64>, None::<u64>, true);
    assert((match (lease, authority) { // checks receiver_exchange_rule with hosted_ownership_retry::exchange in hosted_ownership_retry::receiver_exchange_requires_matching_scope
        (Some(l), Some(a)) => actual matches ReceiverExchange::Protected(x, y) && x == l && y == a,
        (None, None) if !names_agent => actual is Unscoped,
        _ => actual is Refused,
    }) && (protected matches ReceiverExchange::Protected(l, a) && l == 5 && a == 8) && unscoped is Unscoped && refused is Refused);
}

pub fn attempt_window(remaining: Option<u128>) {
    let actual = receiver_attempt_nanos(remaining);
    let initial = receiver_attempt_nanos(None);
    let expired = receiver_attempt_nanos(Some(0));
    let live = receiver_attempt_nanos(Some(1));
    let exact = receiver_attempt_nanos(Some(3_000_000_000));
    let longer = receiver_attempt_nanos(Some(3_000_000_001));
    let ghost expected = match remaining {
        None => Some(6_000_000_000u64),
        Some(0) => None,
        Some(nanos) if nanos < 3_000_000_000 => Some(nanos as u64),
        Some(_) => Some(3_000_000_000u64),
    };
    assert(actual == expected && initial == Some(6_000_000_000u64) && expired is None && live == Some(1u64) && exact == Some(3_000_000_000u64) && longer == exact); // checks receiver_attempt_nanos_rule with hosted_ownership_retry::attempt_window in hosted_ownership_retry::attempt_window_keeps_the_exact_original_bound
}


pub fn retirement_failure(observation: RetirementObservation, expanded: bool, dropped: bool) {
    let actual = retirement_challenge_failure(observation, expanded, dropped);
    let missing = RetirementObservation { challenge: true, reason: RetirementFailure::MissingRoute, status: Some(404), protocol: None, lease_ms: None };
    let auth = RetirementObservation { challenge: true, reason: RetirementFailure::HttpAuthRefused, status: Some(403), protocol: None, lease_ms: None };
    let refused = RetirementObservation { challenge: true, reason: RetirementFailure::HttpRefused, status: Some(599), protocol: None, lease_ms: None };
    let wrong_reason = RetirementObservation { reason: RetirementFailure::Other, ..missing };
    let wrong_phase = RetirementObservation { challenge: false, ..missing };
    let metadata = RetirementObservation { protocol: Some(1), ..missing };
    let absent = RetirementObservation { status: None, ..wrong_reason };
    let gone = retirement_challenge_failure(missing, false, false);
    let expanded_auth = retirement_challenge_failure(auth, true, false);
    let normal_auth = retirement_challenge_failure(auth, false, false);
    let last = retirement_challenge_failure(refused, false, false);
    let other = retirement_challenge_failure(wrong_reason, true, true);
    let foreign = retirement_challenge_failure(wrong_phase, true, true);
    let body = retirement_challenge_failure(metadata, true, true);
    let connected = retirement_challenge_failure(absent, true, true);
    let normal_drop = retirement_challenge_failure(absent, false, true);
    let ghost expected = match observation.status {
        None => expanded && dropped,
        Some(status) => observation.challenge && observation.protocol is None && observation.lease_ms is None
            && match status {
                404 => observation.reason is MissingRoute,
                401 | 403 => expanded && observation.reason is HttpAuthRefused,
                405 => expanded && observation.reason is HttpRefused,
                500..=599 => observation.reason is HttpRefused,
                _ => false,
            },
    };
    assert(actual == expected && gone && expanded_auth && !normal_auth && last && !other && !foreign && !body && connected && !normal_drop); // checks retirement_challenge_failure_rule with hosted_ownership_retry::retirement_failure in hosted_ownership_retry::retirement_failure_requires_exact_observed_challenge
}

pub fn retirement_timeout(expanded: bool, started: bool) {
    let actual = retirement_challenge_timeout(expanded, started);
    let accepted = retirement_challenge_timeout(true, true);
    let waiting = retirement_challenge_timeout(true, false);
    let ordinary = retirement_challenge_timeout(false, true);
    assert(actual == (expanded && started) && accepted && !waiting && !ordinary); // checks retirement_challenge_timeout_rule with hosted_ownership_retry::retirement_timeout in hosted_ownership_retry::retirement_deadline_and_capture_preserve_exact_boundaries
}

pub fn retirement_seconds(expanded: bool) {
    let actual = retirement_challenge_seconds(expanded);
    let extended = retirement_challenge_seconds(true);
    let ordinary = retirement_challenge_seconds(false);
    assert((actual == 2) == expanded && (actual == 3) == !expanded && extended == 2 && ordinary == 3); // checks retirement_challenge_seconds_rule with hosted_ownership_retry::retirement_seconds in hosted_ownership_retry::retirement_deadline_and_capture_preserve_exact_boundaries
}

pub fn capture(challenge: bool, status: u16) {
    let actual = retirement_capture_allowed(challenge, status);
    let missing = retirement_capture_allowed(true, 404);
    let first = retirement_capture_allowed(true, 500);
    let last = retirement_capture_allowed(true, 599);
    let after = retirement_capture_allowed(true, 600);
    let auth = retirement_capture_allowed(true, 403);
    let confirm = retirement_capture_allowed(false, 404);
    assert(actual == (challenge && (status == 404 || 500 <= status <= 599)) && missing && first && last && !after && !auth && !confirm); // checks retirement_capture_rule with hosted_ownership_retry::capture in hosted_ownership_retry::retirement_deadline_and_capture_preserve_exact_boundaries
}

pub fn revoked_lease(expected: u64, observed: u64) {
    let actual = revoked_lease_evictable(expected, observed);
    let exact = revoked_lease_evictable(23, 23);
    let replaced = revoked_lease_evictable(23, 24);
    assert(actual == (observed <= expected && expected <= observed) && exact && !replaced); // checks revoked_lease_evictable_rule with hosted_ownership_retry::revoked_lease in hosted_ownership_retry::lease_eviction_requires_the_original_registration
}

pub fn idle_lease(expected: u64, observed: u64, count: usize) {
    let actual = idle_lease_evictable(expected, observed, count);
    let sole = idle_lease_evictable(23, 23, 1);
    let borrowed = idle_lease_evictable(23, 23, 2);
    let replaced = idle_lease_evictable(23, 24, 1);
    assert(!actual == (observed != expected || count != 1) && sole && !borrowed && !replaced); // checks idle_lease_evictable_rule with hosted_ownership_retry::idle_lease in hosted_ownership_retry::lease_eviction_requires_the_original_registration
}

}
