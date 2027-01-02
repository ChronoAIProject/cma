use cma_core_store::work_schema::sandbox_terminal_receipt_fence;
use cma_core_store::work_schema::settled_rollback::rules::{
    receipt_bounds, receipt_integer, receipt_operation, receipt_runtime_matches,
    rollback_for_display, target_binding_matches, unfinished_failed_request, ReceiptBounds,
    RollbackReceiptRuntime, RollbackTarget,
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

#[test]
fn display_reports_the_original_error_and_keeps_readable_answers() {
    for settled in [false, true] {
        assert_eq!(rollback_for_display::<String>(Ok(settled)), (settled, None));
    }
    let error = SandboxStoreError::Corrupt("invalid op_terminal_result fence".into());
    let (settled, diagnostic) = rollback_for_display(Err(error));
    assert!(!settled);
    assert!(matches!(
        diagnostic,
        Some(SandboxStoreError::Corrupt(detail)) if detail == "invalid op_terminal_result fence"
    ));
}

#[test]
fn rollback_reads_distinguish_absent_fields_from_unreadable_receipts() {
    use cma_core_store::work_schema::settled_rollback::is_settled_rollback_update;
    use cma_sandbox_domain::lease::{ActiveOpLease, MajorOpKind};
    use cma_sandbox_domain::{status::SandboxStatus, OpExecPhase};
    use layer2_core::sandbox::{
        RuntimeBinding, SandboxRuntimeUpdateRequest, SandboxRuntimeUpdateState, TypedFailure,
    };

    let mut sandbox = super::legacy_receipts::sandbox("sbx_rollback");
    sandbox.status = SandboxStatus::Active;
    sandbox.retired_at = None;
    sandbox.lifecycle.runtime_generation_high_water = 2;
    sandbox.runtime = Some(RuntimeBinding {
        runtime_id: "runtime-1".into(),
        boot_id: Some("boot-1".into()),
        runtime_version: "original".into(),
        provision_generation: Some(2),
        bound_at: sandbox.created_at.clone(),
    });
    sandbox.lifecycle.runtime_update = Some(SandboxRuntimeUpdateState {
        checked_at: sandbox.created_at.clone(),
        observed_version: "original".into(),
        request: Some(SandboxRuntimeUpdateRequest {
            target_version: "target".into(),
            requested_at: sandbox.created_at.clone(),
            automatic: false,
            started_at: Some(sandbox.created_at.clone()),
            completed_at: None,
            failed_at: None,
            failure: Some(TypedFailure {
                class: "refused".into(),
                detail: "test refusal".into(),
            }),
            retained_transition: None,
        }),
    });
    let mut lease = ActiveOpLease::successor(
        None,
        "update-1".into(),
        MajorOpKind::UpdateSandboxImage,
        "member-1".into(),
        100,
    )
    .unwrap();
    lease.phase = OpExecPhase::FencingRollback;
    let deadline = lease.deadline_at_ms;
    sandbox.hydrate_operation_lease(Some(lease));

    let row = doc! {
        "op_image_update_result": {
            "rollback": true, "request_id": "request-1", "operation_id": "update-1",
            "receipt_sha256": "a".repeat(64), "rollback_deadline_at_ms": deadline + 100,
            "target_deadline_at_ms": deadline, "write_fence": 1_i32, "origin_fence": 1_i64,
            "generation": 2_i32, "target_image": "target", "original_image": "original",
            "actual_image": "original", "runtime_id": "runtime-1", "boot_id": "boot-1",
        },
        "op_image_update_target": {
            "operation_id": "update-1", "origin_fence": 1_i32, "target_image": "target",
        },
        "op_terminal_result": { "op_fence": 1_i64, "sha256": "b".repeat(64) },
        "op_committed_phase": "fencing_rollback",
    };
    let read = |row: &Document| is_settled_rollback_update(&sandbox, row);
    assert!(read(&row).unwrap());

    for field in [
        "op_image_update_result",
        "op_image_update_target",
        "op_committed_phase",
    ] {
        let mut missing = row.clone();
        missing.remove(field);
        assert!(!read(&missing).unwrap(), "{field}");
        let mut malformed = row.clone();
        malformed.insert(field, 1_i32);
        assert!(
            matches!(read(&malformed), Err(SandboxStoreError::Corrupt(_))),
            "{field}"
        );
    }
    for (parent, fields) in [
        (
            "op_image_update_result",
            &[
                "rollback",
                "request_id",
                "operation_id",
                "receipt_sha256",
                "rollback_deadline_at_ms",
                "target_deadline_at_ms",
                "write_fence",
                "origin_fence",
                "generation",
                "target_image",
                "original_image",
                "actual_image",
                "runtime_id",
            ][..],
        ),
        (
            "op_image_update_target",
            &["operation_id", "origin_fence", "target_image"][..],
        ),
    ] {
        for field in fields {
            let mut missing = row.clone();
            missing.get_document_mut(parent).unwrap().remove(*field);
            assert!(!read(&missing).unwrap(), "{parent}.{field}");
            let mut malformed = row.clone();
            malformed
                .get_document_mut(parent)
                .unwrap()
                .insert(*field, Bson::Array(vec![]));
            assert!(
                matches!(read(&malformed), Err(SandboxStoreError::Corrupt(_))),
                "{parent}.{field}"
            );
        }
    }

    let mut missing_terminal = row.clone();
    missing_terminal.remove("op_terminal_result");
    assert!(!read(&missing_terminal).unwrap());

    let mut bad_terminal = row.clone();
    bad_terminal.insert("op_terminal_result", doc! { "op_fence": "1" });
    bad_terminal.insert("op_committed_phase", false);
    assert!(matches!(
        read(&bad_terminal),
        Err(SandboxStoreError::Corrupt(detail)) if detail == "invalid op_terminal_result fence"
    ));
    bad_terminal.remove("op_image_update_target");
    assert!(!read(&bad_terminal).unwrap());
}
