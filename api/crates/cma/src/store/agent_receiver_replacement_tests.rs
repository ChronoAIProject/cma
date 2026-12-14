use super::*;
use crate::sandbox::native_retire::original_native_runtime_id;
use crate::store::sandbox_mongo_integration_tests::{native_home_fixture::native_home, sandbox};
use crate::store::sandbox_transactions::atomic_update::ImageUpdateTarget;

#[test]
fn image_update_retirement_requires_the_exact_committed_replacement() {
    let mut parent = sandbox("sbx_receiver_replacement");
    parent.status = SandboxStatus::Active;
    let home = native_home(&parent.id);
    let runtime = original_native_runtime_id(&home).unwrap();
    let original = RuntimeBinding {
        boot_id: Some("a".repeat(32)),
        runtime_id: runtime.clone(),
        runtime_version: "source-image".into(),
        provision_generation: Some(2),
        bound_at: parent.created_at.clone(),
    };
    parent.runtime = Some(RuntimeBinding {
        boot_id: Some("b".repeat(32)),
        runtime_version: "target-image".into(),
        provision_generation: Some(3),
        ..original.clone()
    });
    parent.lifecycle.home = Some(Box::new(home));
    parent.lifecycle.runtime_generation_high_water = 3;
    let update = ActiveOpLease::successor(
        None,
        "image-update".into(),
        MajorOpKind::UpdateSandboxImage,
        "test-member".into(),
        0,
    )
    .unwrap();
    let retire = ActiveOpLease::successor(
        Some(&update),
        "retire".into(),
        MajorOpKind::RetireSandbox,
        "test-member".into(),
        0,
    )
    .unwrap();
    parent.hydrate_operation_lease(Some(update.clone()));
    let target = ImageUpdateTarget {
        request_id: "fixture-update-request".into(),
        operation_id: update.op_id.clone(),
        origin_fence: update.originating_fence(),
        target_image: "target-image".into(),
        original,
        generation: 3,
    };
    let mut row = doc! {
        "op_image_update_target": bson::serialize_to_document(&target).unwrap(),
        "op_committed_phase": "executing",
        "op_terminal_result": { "op_fence": 1_i64, "sha256": "c".repeat(64) },
        "op_image_update_result": {
            "request_id": &target.request_id, "operation_id": &update.op_id,
            "origin_fence": 1_i64, "write_fence": 1_i64, "generation": 3_i64,
            "runtime_id": &runtime, "boot_id": "b".repeat(32),
            "actual_image": "target-image", "target_image": "target-image",
            "original_image": "source-image", "rollback": false, "receipt_sha256": "d".repeat(64),
        },
    };
    let (original, ReceiverReplacement::ImageUpdate(successor)) =
        committed_replacement(&row, &parent, &update).unwrap()
    else {
        panic!("expected an Image Update receiver replacement");
    };
    assert_eq!(original.provision_generation, Some(2));
    assert_eq!(successor.generation, 3);
    assert_eq!(successor.boot_id, "b".repeat(32));
    let runtime = RuntimeHandle::new(&original.runtime_id);
    for captured in [1, 2] {
        assert!(matches!(
            retirement::receiver_replacement(&row, &parent, &runtime, captured),
            Some(ReceiverReplacement::ImageUpdate(identity)) if identity == successor
        ));
    }
    for ineligible in [0, 3, 4] {
        assert!(retirement::receiver_replacement(&row, &parent, &runtime, ineligible).is_none());
    }
    let mut rollback = row.clone();
    rollback
        .get_document_mut("op_image_update_result")
        .unwrap()
        .insert("rollback", true);
    assert!(retirement::receiver_replacement(&rollback, &parent, &runtime, 1).is_none());
    let proof = RetirementReplacement::capture(&row, &parent, &retire).unwrap();
    assert_eq!(proof.predecessor, update);
    assert_eq!(proof.retire_fence, retire.op_fence);
    row.get_document_mut("op_image_update_result")
        .unwrap()
        .insert("boot_id", "e".repeat(32));
    assert!(RetirementReplacement::capture(&row, &parent, &retire).is_none());
}
