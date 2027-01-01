use cma_core_store::sandbox_storage::reopen_receipt::{
    admitted_fence, read_receipt, rules::*, ADMITTED_FENCE_FIELD,
};
use layer2_core::sandbox::{lifecycle::MajorOpKind, SandboxStoreError};
use mongodb::bson::{doc, Bson, Document};

#[test]
fn stored_fence_preserves_bson_width() {
    assert_eq!(ADMITTED_FENCE_FIELD, "idle_reopen_admitted_fence");
    assert_eq!(admitted_fence(&doc! {}).unwrap(), None);
    assert_eq!(
        admitted_fence(&doc! {"idle_reopen_admitted_fence": 1_i64}).unwrap(),
        Some(1)
    );
    assert_eq!(
        admitted_fence(&doc! {"idle_reopen_admitted_fence": i64::MAX}).unwrap(),
        Some(9_223_372_036_854_775_807)
    );
    for field in [Bson::Int32(1), Bson::Int64(0), Bson::Int64(-1), Bson::Null] {
        assert!(matches!(
            admitted_fence(&doc! {"idle_reopen_admitted_fence": field}),
            Err(SandboxStoreError::Corrupt(message))
                if message == "retained reopening admission fence is invalid"
        ));
    }
    assert!(matches!(
        read_receipt(&Document::new(), |_| Err(SandboxStoreError::Corrupt("parent".into()))),
        Err(SandboxStoreError::Corrupt(message)) if message == "parent"
    ));
}

#[test]
fn receipt_envelope_fences_parent_and_revision() {
    let parent = ReceiptParent {
        sandbox: "sbx-fixture",
        owner: "owner",
        revision: 9,
    };
    let first = ReceiptEnvelope {
        version: 1,
        sandbox: "sbx-fixture",
        owner: "owner",
        predecessor: 8,
        revision: 9,
        key: b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        snapshot: b"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        result: b"cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc",
        accepted_at: Some(0),
        authorized: true,
    };
    assert!(reopen_envelope(first, parent));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            authorized: false,
            ..first
        },
        parent
    ));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            version: 2,
            ..first
        },
        parent
    ));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            owner: "foreign",
            ..first
        },
        parent
    ));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            predecessor: 7,
            ..first
        },
        parent
    ));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            snapshot: b"B",
            ..first
        },
        parent
    ));
    assert!(!reopen_envelope(
        ReceiptEnvelope {
            accepted_at: None,
            ..first
        },
        parent
    ));
}

#[test]
fn numbered_fence_uses_last_separator_after_prefix() {
    assert_eq!(
        reopen_numbered_suffix(b"retained-reopen:a:1:3", b"retained-reopen:"),
        Some(20)
    );
    assert_eq!(
        reopen_numbered_suffix(b"retained-reopen::3", b"retained-reopen:"),
        Some(17)
    );
    assert_eq!(
        reopen_numbered_suffix(b"retained-reopen:3", b"retained-reopen:"),
        None
    );
    assert_eq!(
        reopen_numbered_suffix(b"foreign:a:3", b"retained-reopen:"),
        None
    );
}

#[test]
fn numbered_receipts_require_the_original_revive_origin() {
    let lease = ReceiptLease {
        operation: "original",
        origin: 7,
        kind: MajorOpKind::ReviveSandbox,
    };
    assert!(reopen_numbered_authority(
        "original",
        "original",
        7,
        Some(7),
        12,
        12,
        Some(lease)
    ));
    assert!(!reopen_numbered_authority(
        "original",
        "original",
        7,
        Some(8),
        12,
        12,
        Some(lease)
    ));
    assert!(!reopen_numbered_authority(
        "original",
        "different",
        7,
        Some(7),
        12,
        12,
        Some(lease)
    ));
    // The same operation ID under another kind is no Revive, whatever the parent revision.
    for parent_revision in [12, 13] {
        assert!(!reopen_numbered_authority(
            "original",
            "original",
            7,
            Some(7),
            12,
            parent_revision,
            Some(ReceiptLease {
                kind: MajorOpKind::PauseSandbox,
                ..lease
            })
        ));
    }
    let successor = ReceiptLease {
        operation: "successor",
        origin: 8,
        kind: MajorOpKind::PauseSandbox,
    };
    assert!(reopen_numbered_authority(
        "original",
        "original",
        7,
        None,
        12,
        13,
        Some(successor)
    ));
    assert!(!reopen_numbered_authority(
        "original",
        "original",
        7,
        None,
        12,
        12,
        Some(successor)
    ));
}

#[test]
fn historical_receipts_refuse_numbered_authority() {
    let history = HistoricalAuthority {
        operation: "sandbox-lifecycle-v1:sbx-fixture:7",
        canonical: "sandbox-lifecycle-v1:sbx-fixture:7",
        generation: 7,
        next_authority: 8,
        receipt_revision: 12,
        parent_revision: 12,
    };
    assert!(reopen_historical_authority(history, None, None, None));
    assert!(!reopen_historical_authority(history, Some(7), None, None));
    let lease = ReceiptLease {
        operation: "numbered",
        origin: 7,
        kind: MajorOpKind::ReviveSandbox,
    };
    assert!(!reopen_historical_authority(
        history,
        None,
        Some(lease),
        Some("numbered")
    ));
    let resumed = ReceiptLease {
        operation: history.operation,
        ..lease
    };
    assert!(reopen_historical_authority(
        history,
        None,
        Some(resumed),
        Some("numbered")
    ));
    assert!(!reopen_historical_authority(
        history,
        None,
        Some(ReceiptLease {
            kind: MajorOpKind::PauseSandbox,
            ..resumed
        }),
        Some("numbered")
    ));
    assert!(!reopen_historical_authority(
        HistoricalAuthority {
            generation: 8,
            ..history
        },
        None,
        None,
        None
    ));
}

#[test]
fn positive_decimal_matches_unsigned_fence_bounds() {
    assert_eq!(reopen_decimal(b"+0007"), Some(7));
    assert_eq!(
        reopen_decimal(b"18446744073709551615"),
        Some(18_446_744_073_709_551_615)
    );
    for invalid in [
        b"0".as_slice(),
        b"",
        b"+",
        b"-1",
        b" 1",
        b"18446744073709551616",
    ] {
        assert_eq!(reopen_decimal(invalid), None, "{invalid:?}");
    }
}

#[tokio::test]
async fn retained_reopen_constructs_before_polling() {
    use cma_core_store::sandbox_storage::reopen_futures::box_retained_reopen;

    let mut constructed = false;
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    let polling = AtomicUsize::new(0);
    let future = box_retained_reopen(|| {
        constructed = true;
        async {
            polling.store(1, Relaxed);
            17
        }
    });
    assert!(constructed);
    assert_eq!(polling.load(Relaxed), 0);
    assert_eq!(future.await, 17);
    assert_eq!(polling.load(Relaxed), 1);
}
