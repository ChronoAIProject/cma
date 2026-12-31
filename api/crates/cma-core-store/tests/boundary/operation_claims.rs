use cma_core_store::operation_claims::rules::{
    completion_replay, same_bytes, CompletionEvidence, CompletionReplay,
};

#[test]
fn full_outcome_bytes_are_compared() {
    assert!(same_bytes(&[0, 128, 255], &[0, 128, 255]));
    assert!(!same_bytes(&[0, 128, 255], &[0, 128, 254]));
    assert!(!same_bytes(&[0, 128, 255], &[0, 128]));
}

#[test]
fn losing_the_write_acknowledgement_requires_exact_stored_receipt() {
    assert_eq!(
        completion_replay(None, "owner", &[7; 32], &[0, 255]),
        CompletionReplay::Missing,
    );
    for (owner, fingerprint, outcome, expected) in [
        (
            None,
            &[7][..],
            Some(&[0, 255][..]),
            CompletionReplay::Replaced,
        ),
        (Some("previous"), &[7][..], None, CompletionReplay::Replaced),
        (
            Some("owner"),
            &[7][..],
            None,
            CompletionReplay::MalformedFingerprint { width: 1 },
        ),
        (
            Some("owner"),
            &[8; 32][..],
            None,
            CompletionReplay::ChangedFingerprint,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            None,
            CompletionReplay::Unfinished,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            Some(&[0][..]),
            CompletionReplay::DifferentOutcome,
        ),
        (
            Some("owner"),
            &[7; 32][..],
            Some(&[0, 255][..]),
            CompletionReplay::Confirmed,
        ),
    ] {
        assert_eq!(
            completion_replay(
                Some(CompletionEvidence {
                    owner,
                    fingerprint,
                    outcome
                }),
                "owner",
                &[7; 32],
                &[0, 255],
            ),
            expected,
        );
    }
}
