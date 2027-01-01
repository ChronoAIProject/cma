use cma_core_store::{
    agent_capacity_recovery::source_receipt::rules::recovery_source_head,
    agent_log_segments::writer_reconcile::rules::{
        receipt_predecessor_matches, ReceiptHead, ReceiptPosition, SealPosition,
    },
    agent_log_storage::publication_admission::rules::{DigestKind, Fingerprint},
};

#[test]
fn captured_head_uses_the_receipt_predecessor() {
    let initial = ReceiptPosition {
        incarnation: "incarnation",
        revision: 1,
        last: 0,
        ordinal: 0,
        predecessor: None,
    };
    assert!(matches!(
        recovery_source_head(&initial, &initial),
        ReceiptHead::Current
    ));

    let original = ReceiptPosition {
        incarnation: "incarnation",
        revision: 12,
        last: 40,
        ordinal: 1,
        predecessor: Some(Fingerprint {
            kind: DigestKind::Generic,
            bytes: &[1],
        }),
    };
    let later = ReceiptPosition {
        incarnation: "incarnation",
        revision: 13,
        last: 41,
        ordinal: 2,
        predecessor: Some(Fingerprint {
            kind: DigestKind::Generic,
            bytes: &[2],
        }),
    };
    assert!(matches!(
        recovery_source_head(&original, &later),
        ReceiptHead::Predecessor(0)
    ));
    for head in [
        ReceiptPosition {
            revision: 12,
            predecessor: None,
            ..later
        },
        ReceiptPosition {
            incarnation: "foreign",
            predecessor: None,
            ..later
        },
        ReceiptPosition { last: 39, ..later },
    ] {
        assert!(matches!(
            recovery_source_head(&original, &head),
            ReceiptHead::Invalid
        ));
    }

    let wrong_previous = ReceiptPosition {
        incarnation: "incarnation",
        revision: 13,
        last: 41,
        ordinal: 1,
        predecessor: Some(Fingerprint {
            kind: DigestKind::Reserved(128),
            bytes: &[1],
        }),
    };
    assert!(matches!(
        recovery_source_head(&original, &wrong_previous),
        ReceiptHead::Invalid
    ));

    let seal = SealPosition {
        agent: "agent",
        incarnation: "incarnation",
        ordinal: 0,
        end: 40,
        digest: Fingerprint {
            kind: DigestKind::Generic,
            bytes: &[1],
        },
    };
    assert!(receipt_predecessor_matches(
        "agent",
        "incarnation",
        0,
        40,
        &original.predecessor,
        &seal,
    ));
    assert!(!receipt_predecessor_matches(
        "agent",
        "incarnation",
        1,
        40,
        &original.predecessor,
        &seal,
    ));
    assert!(!receipt_predecessor_matches(
        "agent",
        "incarnation",
        0,
        39,
        &original.predecessor,
        &seal,
    ));
}
