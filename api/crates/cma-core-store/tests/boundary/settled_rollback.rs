use cma_core_store::work_schema::sandbox_terminal_receipt_fence;
use cma_core_store::work_schema::settled_rollback::rules::{
    receipt_bounds, receipt_integer, receipt_operation, receipt_runtime_matches,
    target_binding_matches, unfinished_failed_request, ReceiptBounds, RollbackReceiptRuntime,
    RollbackTarget,
};
use layer2_core::sandbox::store::SandboxStoreError;
use mongodb::bson::{doc, Bson, Document};

#[test]
fn retained_receipt_binds_both_images_and_runtime() {
    let receipt = RollbackReceiptRuntime {
        target_image: Some("wanted"),
        original_image: Some("old"),
        actual_image: Some("old"),
        runtime_id: Some("runtime-1"),
    };
    assert!(receipt_runtime_matches(
        receipt,
        "wanted",
        "old",
        "runtime-1"
    ));
    for changed in [
        RollbackReceiptRuntime {
            target_image: None,
            ..receipt
        },
        RollbackReceiptRuntime {
            original_image: Some("wanted"),
            ..receipt
        },
        RollbackReceiptRuntime {
            actual_image: Some("wanted"),
            ..receipt
        },
        RollbackReceiptRuntime {
            runtime_id: Some("runtime-2"),
            ..receipt
        },
    ] {
        assert!(!receipt_runtime_matches(
            changed,
            "wanted",
            "old",
            "runtime-1"
        ));
    }
}

#[test]
fn retained_target_binds_operation_origin_and_image() {
    let target = RollbackTarget {
        operation_id: Some("update-1"),
        origin_fence: Some(7),
        target_image: Some("wanted"),
    };
    assert!(target_binding_matches(target, "update-1", 7, "wanted"));
    for changed in [
        RollbackTarget {
            operation_id: Some("update-2"),
            ..target
        },
        RollbackTarget {
            origin_fence: Some(8),
            ..target
        },
        RollbackTarget {
            target_image: Some("old"),
            ..target
        },
        RollbackTarget {
            target_image: None,
            ..target
        },
    ] {
        assert!(!target_binding_matches(changed, "update-1", 7, "wanted"));
    }
}

#[test]
fn rollback_recognizes_only_an_unfinished_failed_request() {
    assert!(unfinished_failed_request(true, false, false, true, false));
    assert!(!unfinished_failed_request(false, false, false, true, false));
    assert!(!unfinished_failed_request(true, true, false, true, false));
    assert!(!unfinished_failed_request(true, false, true, true, false));
    assert!(!unfinished_failed_request(true, false, false, false, false));
    assert!(!unfinished_failed_request(true, false, false, true, true));
}

#[test]
fn rollback_receipt_keeps_the_exact_fences_and_target_deadline() {
    assert_eq!(
        receipt_bounds(Some(200), Some(100), Some(7), Some(7), Some(3)),
        Some(ReceiptBounds {
            target_deadline_at_ms: 100,
            write_fence: 7,
            origin_fence: 7,
            generation: 3,
        }),
    );
    assert_eq!(
        receipt_bounds(None, Some(100), Some(7), Some(7), Some(3)),
        None
    );
    assert_eq!(
        receipt_bounds(Some(200), None, Some(7), Some(7), Some(3)),
        None
    );
    assert_eq!(
        receipt_bounds(Some(200), Some(100), Some(7), Some(8), Some(3)),
        None
    );
    assert_eq!(
        receipt_bounds(Some(200), Some(100), Some(7), Some(0), Some(3)),
        None
    );
    assert_eq!(
        receipt_bounds(Some(200), Some(100), Some(7), Some(7), Some(0)),
        None
    );
}

#[test]
fn rollback_receipt_requires_its_flag_and_stored_identity() {
    let digest = [b'a'; 64];
    let uppercase = [b'A'; 64];
    let operation = receipt_operation(Some(true), Some("request"), Some("update-1"), Some(&digest));
    assert_eq!(operation, Some("update-1"));
    assert_eq!(
        receipt_operation(
            Some(false),
            Some("request"),
            Some("update-1"),
            Some(&digest)
        ),
        None
    );
    assert_eq!(
        receipt_operation(Some(true), Some(""), Some("update-1"), Some(&digest)),
        None
    );
    assert_eq!(
        receipt_operation(Some(true), Some("request"), Some(""), Some(&digest)),
        None
    );
    assert_eq!(
        receipt_operation(
            Some(true),
            Some("request"),
            Some("update-1"),
            Some(&uppercase)
        ),
        None
    );
    assert_eq!(
        receipt_operation(
            Some(true),
            Some("request"),
            Some("update-1"),
            Some(&digest[..63])
        ),
        None
    );
}

#[test]
fn terminal_receipt_keeps_bson_widths_and_refusal_order() {
    assert_eq!(receipt_integer(None, Some(-7)), Some(-7));
    assert_eq!(
        receipt_integer(Some(4_294_967_296), None),
        Some(4_294_967_296)
    );
    assert_eq!(receipt_integer(Some(9), Some(8)), Some(9));
    assert_eq!(receipt_integer(None, None), None);
    assert_eq!(
        sandbox_terminal_receipt_fence(&Document::new()).unwrap(),
        None
    );
    assert_eq!(
        sandbox_terminal_receipt_fence(&doc! { "op_terminal_result": Bson::Null }).unwrap(),
        None
    );
    for fence in [Bson::Int32(0), Bson::Int64(0)] {
        let row = doc! { "op_terminal_result": { "op_fence": fence, "sha256": "a".repeat(64) } };
        assert_eq!(sandbox_terminal_receipt_fence(&row).unwrap(), Some(0));
    }
    for (stored, expected) in [
        (Bson::Boolean(false), "invalid op_terminal_result document"),
        (
            Bson::Document(doc! { "op_fence": -1_i64 }),
            "invalid op_terminal_result fence",
        ),
        (
            Bson::Document(doc! { "op_fence": "1", "sha256": "a".repeat(64) }),
            "invalid op_terminal_result fence",
        ),
        (
            Bson::Document(doc! { "op_fence": 1_i64, "sha256": "A".repeat(64) }),
            "invalid op_terminal_result sha256",
        ),
    ] {
        assert!(matches!(
            sandbox_terminal_receipt_fence(&doc! { "op_terminal_result": stored }),
            Err(SandboxStoreError::Corrupt(detail)) if detail == expected
        ));
    }
}
