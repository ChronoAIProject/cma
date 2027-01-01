use cma_sandbox_adapter::hosted_stale_turn_transport_policy::*;

#[test]
fn stale_turn_authority_and_route_preserve_original_observations() {
    for qualified in [false, true] {
        for native in [false, true] {
            for direct in [false, true] {
                assert_eq!(
                    stale_turn_transport_allowed(qualified, native, direct),
                    qualified && native && !direct
                );
            }
        }
    }
    assert!(stale_turn_owner_matches("agent", 7, "agent", 7));
    assert!(!stale_turn_owner_matches("agent", 7, "other", 7));
    assert!(!stale_turn_owner_matches("agent", 7, "agent", 8));
    assert!(stale_turn_target_matches(
        "runtime",
        Some("sandbox"),
        "runtime",
        "sandbox"
    ));
    assert!(!stale_turn_target_matches(
        "other",
        Some("sandbox"),
        "runtime",
        "sandbox"
    ));
    assert!(!stale_turn_target_matches(
        "runtime", None, "runtime", "sandbox"
    ));
    assert!(!stale_turn_target_matches(
        "runtime",
        Some("other"),
        "runtime",
        "sandbox"
    ));
}

#[test]
fn unwritten_requires_digest_stream_and_exact_receipt() {
    let digest = "a".repeat(64);
    assert!(stale_turn_unwritten_request_allowed(
        &digest,
        Some("stream")
    ));
    assert!(!stale_turn_unwritten_request_allowed(&digest, None));
    assert!(!stale_turn_unwritten_request_allowed(
        &"A".repeat(64),
        Some("stream")
    ));
    assert!(!stale_turn_unwritten_request_allowed(
        &"a".repeat(63),
        Some("stream")
    ));
    assert!(stale_turn_unwritten_receipt_allowed(true, &digest, &digest));
    assert!(!stale_turn_unwritten_receipt_allowed(
        false, &digest, &digest
    ));
    assert!(!stale_turn_unwritten_receipt_allowed(
        true,
        &"b".repeat(64),
        &digest
    ));
}

#[test]
fn stale_turn_response_and_evidence_limits_are_exact() {
    use StaleTurnReplyRoute::*;
    for (status, route) in [
        (199, Unconfirmed),
        (200, Read),
        (299, Read),
        (300, Unconfirmed),
        (403, Unconfirmed),
        (404, Unsupported),
        (501, Unsupported),
        (502, Unconfirmed),
    ] {
        assert_eq!(stale_turn_reply_route(status), route);
    }
    for status in [199, 200, 201, 202, 204, 300] {
        assert_eq!(
            stale_turn_action_status_allowed(true, status),
            status == 202
        );
        assert_eq!(
            stale_turn_action_status_allowed(false, status),
            status == 200
        );
    }
    for (requested, expected) in [
        (0, 0),
        (4095, 4095),
        (4096, 4096),
        (4097, 4096),
        (usize::MAX, 4096),
    ] {
        assert_eq!(
            stale_turn_evidence_bound(requested, cma_runtime_wire::stale_turn::MAX_SEAL_BYTES),
            expected
        );
    }
}
