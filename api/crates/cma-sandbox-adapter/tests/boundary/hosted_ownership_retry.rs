use cma_sandbox_adapter::hosted_provider_ownership_retry_policy::*;

#[test]
fn challenge_retry_uses_only_initial_observed_status() {
    for challenge in [false, true] {
        for started in [false, true] {
            for status in [
                None,
                Some(199),
                Some(200),
                Some(299),
                Some(300),
                Some(401),
                Some(403),
            ] {
                let success = matches!(status, Some(200 | 299));
                assert_eq!(
                    challenge_headers_observed(challenge, status),
                    challenge && success
                );
                for failure in [
                    RetryFailure::Deadline,
                    RetryFailure::HttpAuthRefused,
                    RetryFailure::Other,
                ] {
                    let retry = match failure {
                        RetryFailure::Deadline => success || status.is_none(),
                        RetryFailure::HttpAuthRefused => status == Some(403),
                        RetryFailure::Other => false,
                    };
                    assert_eq!(
                        challenge_failure_retry(challenge, failure, status, started),
                        challenge && started && retry
                    );
                }
            }
        }
    }
}

#[test]
fn challenge_refusal_keeps_protocol_lease_nonce_order() {
    for (protocol, lease, nonce, refusal) in [
        (1, 3, false, Some(ChallengeRefusal::ProtocolMismatch)),
        (1, 4, true, Some(ChallengeRefusal::ProtocolMismatch)),
        (2, 3, false, Some(ChallengeRefusal::LeaseMismatch)),
        (2, 3, true, Some(ChallengeRefusal::LeaseMismatch)),
        (2, 4, false, Some(ChallengeRefusal::MalformedNonce)),
        (2, 4, true, None),
    ] {
        assert_eq!(
            owner_challenge_refusal(protocol, 2, lease, 4, nonce),
            refusal
        );
    }
}

#[test]
fn receiver_exchange_requires_matching_scope() {
    for lease in [None, Some(5u64)] {
        for authority in [None, Some(8u64)] {
            for named in [false, true] {
                match (
                    lease,
                    authority,
                    named,
                    select_receiver_exchange(lease, authority, named),
                ) {
                    (Some(5), Some(8), _, ReceiverExchange::Protected(5, 8)) => {}
                    (None, None, false, ReceiverExchange::Unscoped) => {}
                    (None, None, true, ReceiverExchange::Refused) => {}
                    (Some(5), None, _, ReceiverExchange::Refused) => {}
                    (None, Some(8), _, ReceiverExchange::Refused) => {}
                    _ => panic!("receiver scope differs"),
                }
            }
        }
    }
}

#[test]
fn attempt_window_keeps_the_exact_original_bound() {
    for (remaining, expected) in [
        (None, Some(6_000_000_000u64)),
        (Some(0), None),
        (Some(1), Some(1)),
        (Some(2_999_999_999), Some(2_999_999_999)),
        (Some(3_000_000_000), Some(3_000_000_000)),
        (Some(3_000_000_001), Some(3_000_000_000)),
        (Some(u128::MAX), Some(3_000_000_000)),
    ] {
        assert_eq!(receiver_attempt_nanos(remaining), expected);
    }
}

#[test]
fn retirement_failure_requires_exact_observed_challenge() {
    use RetirementFailure::*;
    for (status, expected_normal, expected_expanded, expected_reason) in [
        (401, false, true, HttpAuthRefused),
        (403, false, true, HttpAuthRefused),
        (404, true, true, MissingRoute),
        (405, false, true, HttpRefused),
        (499, false, false, HttpRefused),
        (500, true, true, HttpRefused),
        (599, true, true, HttpRefused),
        (600, false, false, HttpRefused),
        (200, false, false, Other),
    ] {
        for reason in [MissingRoute, HttpAuthRefused, HttpRefused, Other] {
            for challenge in [false, true] {
                for protocol in [None, Some(0)] {
                    for lease_ms in [None, Some(0)] {
                        let observation = RetirementObservation {
                            challenge,
                            reason,
                            status: Some(status),
                            protocol,
                            lease_ms,
                        };
                        let exact = challenge
                            && reason == expected_reason
                            && protocol.is_none()
                            && lease_ms.is_none();
                        assert_eq!(
                            retirement_challenge_failure(observation, false, true),
                            exact && expected_normal
                        );
                        assert_eq!(
                            retirement_challenge_failure(observation, true, true),
                            exact && expected_expanded
                        );
                    }
                }
            }
        }
    }
    let absent = RetirementObservation {
        challenge: false,
        reason: Other,
        status: None,
        protocol: Some(1),
        lease_ms: Some(1),
    };
    assert!(retirement_challenge_failure(absent, true, true));
    assert!(!retirement_challenge_failure(absent, false, true));
    assert!(!retirement_challenge_failure(absent, true, false));
}

#[test]
fn retirement_deadline_and_capture_preserve_exact_boundaries() {
    for (expanded, seconds) in [(false, 3), (true, 2)] {
        assert_eq!(retirement_challenge_seconds(expanded), seconds);
        assert_eq!(retirement_challenge_timeout(expanded, true), expanded);
        assert!(!retirement_challenge_timeout(expanded, false));
    }
    for (status, eligible) in [
        (403, false),
        (404, true),
        (405, false),
        (499, false),
        (500, true),
        (599, true),
        (600, false),
    ] {
        assert_eq!(retirement_capture_allowed(true, status), eligible);
        assert!(!retirement_capture_allowed(false, status));
    }
}

#[test]
fn lease_eviction_requires_the_original_registration() {
    assert!(revoked_lease_evictable(23, 23));
    assert!(!revoked_lease_evictable(23, 24));
    assert!(!revoked_lease_evictable(24, 23));
    for observed in [22, 23, 24] {
        for count in [0, 1, 2, usize::MAX] {
            assert_eq!(
                idle_lease_evictable(23, observed, count),
                observed == 23 && count == 1
            );
        }
    }
}
