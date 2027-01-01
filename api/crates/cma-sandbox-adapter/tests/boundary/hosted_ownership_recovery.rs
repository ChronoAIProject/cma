use cma_sandbox_adapter::hosted_provider_ownership_recovery_policy::*;

#[test]
fn ownership_http_status_and_chunk_limit_preserve_boundaries() {
    assert_eq!(OWNERSHIP_RESPONSE_LIMIT, 4096);
    for (retained, incoming, fits) in [
        (0, 4096, true),
        (4095, 1, true),
        (4095, 2, false),
        (4096, 0, true),
        (4096, 1, false),
        (usize::MAX, 0, true),
        (usize::MAX, 1, false),
    ] {
        assert_eq!(ownership_reply_chunk_fits(retained, incoming), fits);
    }
    for (status, expected) in [
        (199, false),
        (200, true),
        (299, true),
        (300, false),
        (404, false),
        (599, false),
    ] {
        assert_eq!(ownership_reply_success(status), expected);
    }
}

#[test]
fn only_watermark_missing_has_its_original_typed_refusal() {
    use SandboxOwnershipResponse::*;
    for (path, status, expected) in [
        ("watermark", 404, WatermarkUnavailable),
        ("confirm", 404, Refuse),
        ("watermark", 403, Refuse),
        ("watermark", 500, Refuse),
        ("confirm", 200, Accept),
        ("confirm", 299, Accept),
        ("confirm", 300, Refuse),
    ] {
        assert_eq!(
            sandbox_ownership_response(path, "watermark", status),
            expected
        );
    }
}

#[test]
fn committed_successor_requires_all_four_identity_coordinates() {
    let original = CommittedReceiverIdentity {
        sandbox: "sandbox",
        generation: 2,
        home: "home",
        boot: "boot",
    };
    assert!(committed_receiver_identity_matches(original, original));
    for changed in [
        CommittedReceiverIdentity {
            sandbox: "other",
            ..original
        },
        CommittedReceiverIdentity {
            generation: 3,
            ..original
        },
        CommittedReceiverIdentity {
            home: "other",
            ..original
        },
        CommittedReceiverIdentity {
            boot: "other",
            ..original
        },
    ] {
        assert!(!committed_receiver_identity_matches(changed, original));
    }
}
