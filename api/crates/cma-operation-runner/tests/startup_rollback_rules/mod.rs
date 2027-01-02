use cma_operation_runner::fenced_timeout::startup_rollback_rules::*;
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};

const CHECKOUT_DIGEST: &[u8] = b"00112233AABBCCDD44556677eeff889900112233AABBCCDD44556677eeff8899";

#[test]
fn checkout_receipt_keeps_the_key_and_digest_format() {
    assert!(startup_checkout_refusal_matches(
        Some("open"),
        "open",
        CHECKOUT_DIGEST,
        "checkout"
    ));
    assert!(!startup_checkout_refusal_matches(
        None,
        "open",
        CHECKOUT_DIGEST,
        "checkout"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "other",
        CHECKOUT_DIGEST,
        "checkout"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &CHECKOUT_DIGEST[..63],
        "checkout"
    ));
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        CHECKOUT_DIGEST,
        ""
    ));
    let mut malformed = CHECKOUT_DIGEST.to_vec();
    malformed[63] = b'g';
    assert!(!startup_checkout_refusal_matches(
        Some("open"),
        "open",
        &malformed,
        "checkout"
    ));
}

#[test]
fn checkout_receipt_requires_a_startup_rollback_fence() {
    assert!(startup_checkout_lease_allowed(true, true));
    assert!(!startup_checkout_lease_allowed(true, false));
    assert!(!startup_checkout_lease_allowed(false, true));
    assert!(!startup_checkout_lease_allowed(false, false));
}

#[test]
fn startup_rollback_refuses_foreign_or_incomplete_checkout_evidence() {
    use MajorOpKind::{RestartAgent, StartAgent};
    use OpExecPhase::{Executing, FencingRollback};

    for (kind, phase, key, digest, detail, expected) in [
        (
            StartAgent,
            FencingRollback,
            "open",
            CHECKOUT_DIGEST,
            "checkout",
            true,
        ),
        (
            StartAgent,
            Executing,
            "open",
            CHECKOUT_DIGEST,
            "checkout",
            false,
        ),
        (
            RestartAgent,
            FencingRollback,
            "open",
            CHECKOUT_DIGEST,
            "checkout",
            false,
        ),
        (
            StartAgent,
            FencingRollback,
            "foreign",
            CHECKOUT_DIGEST,
            "checkout",
            false,
        ),
        (
            StartAgent,
            FencingRollback,
            "open",
            b"" as &[u8],
            "checkout",
            false,
        ),
        (
            StartAgent,
            FencingRollback,
            "open",
            CHECKOUT_DIGEST,
            "",
            false,
        ),
    ] {
        assert_eq!(
            startup_worktree_rollback_matches(kind, phase, "open", key, digest, detail),
            expected
        );
    }
}
