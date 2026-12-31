use cma_core_store::sandbox_storage::image_update_dispatch::ingress::open_image_update_query;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::sandbox::{Sandbox, SandboxStatus, SandboxStoreError};
use mongodb::bson::doc;

const TARGET: &str = "registry.example/runtime@sha256:1111111111111111111111111111111111111111111111111111111111111111";

fn sandbox_with_custody(status: SandboxStatus, kind: MajorOpKind, fence: u64) -> Sandbox {
    let mut sandbox = super::legacy_receipts::sandbox("sbx-image");
    let mut lease =
        ActiveOpLease::successor(None, "stored-operation".into(), kind, "member".into(), 0)
            .expect("fixture lease");
    lease.op_fence = fence;
    lease.phase = OpExecPhase::FencingRollback;
    sandbox.status = status;
    sandbox.hydrate_operation_lease(Some(lease));
    sandbox
}

#[test]
fn routes_direct_and_deferred_updates_to_their_original_fields() {
    let rotating = sandbox_with_custody(
        SandboxStatus::Rotating,
        MajorOpKind::UpdateSandboxImage,
        i64::MAX as u64,
    );
    let mut reviving = sandbox_with_custody(SandboxStatus::Reviving, MajorOpKind::ReviveSandbox, 7);
    reviving
        .hydrate_pending_followup_update(Some(TARGET.into()))
        .unwrap();

    let (direct, projection) = open_image_update_query(&rotating, TARGET).unwrap().unwrap();
    assert_eq!(projection, doc! {"_id": 1_i32});
    assert_eq!(
        direct,
        doc! {"$and": [
            {"op_image_update_target.operation_id": "stored-operation", "op_image_update_target.target_image": TARGET},
            {"_id": "sbx-image", "owner": "owner", "status": "rotating", "op_lease.op_id": "stored-operation", "op_lease.op_fence": i64::MAX},
        ]}
    );
    let (deferred, projection) = open_image_update_query(&reviving, TARGET).unwrap().unwrap();
    assert_eq!(projection, doc! {"_id": 1_i32});
    assert_eq!(
        deferred,
        doc! {"$and": [
            {"op_image_update_intent.first_leg_id": "stored-operation", "op_image_update_intent.target_image": TARGET},
            {"_id": "sbx-image", "owner": "owner", "status": "reviving", "op_lease.op_id": "stored-operation", "op_lease.op_fence": 7_i64},
        ]}
    );
    let [target, identity]: &[mongodb::bson::Bson; 2] = deferred
        .get_array("$and")
        .unwrap()
        .as_slice()
        .try_into()
        .unwrap();
    assert_eq!(
        target
            .as_document()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "op_image_update_intent.first_leg_id",
            "op_image_update_intent.target_image"
        ]
    );
    assert_eq!(
        identity
            .as_document()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        [
            "_id",
            "owner",
            "status",
            "op_lease.op_id",
            "op_lease.op_fence"
        ]
    );
}

#[test]
fn ineligible_ingress_never_checks_the_fence() {
    let outside = i64::MAX as u64 + 1;
    let mut sandbox =
        sandbox_with_custody(SandboxStatus::Reviving, MajorOpKind::ReviveSandbox, outside);
    assert!(open_image_update_query(&sandbox, TARGET).unwrap().is_none());
    sandbox
        .hydrate_pending_followup_update(Some(TARGET.into()))
        .unwrap();
    assert!(open_image_update_query(&sandbox, "wrong-image")
        .unwrap()
        .is_none());
    assert!(
        matches!(open_image_update_query(&sandbox, TARGET), Err(SandboxStoreError::Corrupt(message))
        if message == "in-flight image update fence exceeds the BSON integer range")
    );

    sandbox.status = SandboxStatus::Rotating;
    assert!(open_image_update_query(&sandbox, TARGET).unwrap().is_none());
    sandbox.status = SandboxStatus::Paused;
    assert!(open_image_update_query(&sandbox, TARGET).unwrap().is_none());
    sandbox.status = SandboxStatus::Reviving;
    sandbox.hydrate_operation_lease(None);
    assert!(open_image_update_query(&sandbox, TARGET).unwrap().is_none());
}
