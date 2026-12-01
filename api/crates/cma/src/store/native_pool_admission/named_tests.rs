use super::*;
use crate::sandbox::worker::fenced_timeout::{OperationResource, QuiescenceTarget};
use crate::store::native_cold_pool_retirements::tests::binding;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::SandboxId;
use mongodb::bson::{self, DateTime};

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn named_claim_readback_releases_the_original_permit_after_its_audit_seals() {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set required");
    let client = mongodb::Client::with_uri_str(uri).await.unwrap();
    let database = client.database(&format!(
        "cma_named_claim_{}",
        uuid::Uuid::new_v4().simple()
    ));
    let first = MongoNativePoolAdmission::open(&database, "fixture", "ns", "deployment")
        .unwrap()
        .with_audit_recording(Some("fixture-audit".into()), false);
    let replacement = MongoNativePoolAdmission::open(&database, "fixture", "ns", "deployment")
        .unwrap()
        .with_audit_recording(Some("fixture-audit".into()), false);
    let pool = binding();
    let id = SandboxId("sbx_named_claim".into());
    let key = DeterministicKeyTree::runtime_allocation_name(id.as_str());
    let now = DateTime::now().timestamp_millis();
    let original = OperationContext {
        sandbox_id: id.clone(),
        resource: OperationResource::Sandbox,
        lease: ActiveOpLease::successor(
            None,
            "fixture-create".into(),
            MajorOpKind::ProvisionSandbox,
            "original".into(),
            now,
        )
        .unwrap(),
        owner_epoch: 1,
        runtime_generation: 1,
        attempt: 0,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: key.clone(),
            claim: None,
            controller: None,
        },
    };
    let allocation = NativePoolAllocation {
        sandbox_id: id.as_str(),
        generation: 1,
        config_sha256: &pool.config_sha256,
    };
    let sandboxes = database.collection::<Document>(crate::store::sandbox_mongo::SANDBOXES);
    sandboxes.insert_one(doc! {
        "_id": id.as_str(), "status": "provisioning",
        "shard_id": i32::from(layer2_core::sandbox_shard_id(id.as_str())),
        "owner_epoch": 1_i64, "runtime_generation": 1_i64,
        "op_lease": bson::serialize_to_document(&original.lease).unwrap(),
        "op_quiescence_target": bson::serialize_to_bson(&original.quiescence_target).unwrap(),
        "op_create_allocation_dispatch":
            crate::store::sandbox_admission::atomic_create::cold_allocation_dispatch(&original).unwrap(),
        "record": {"lifecycle": {"home": {"native_pool": {"request": {
            "pool": bson::serialize_to_document(&pool).unwrap(),
        }}}}},
    }).await.unwrap();

    let permit = COLD_CREATE_LEASE
        .scope(original.clone(), first.reserve_named(&allocation, &key))
        .await
        .unwrap();
    let audit = NativePoolAuditRequest {
        sequence: 1,
        audit_id: "fixture-send".into(),
        method: "POST".into(),
        path: "/fixture/claims".into(),
        name: key.clone(),
        request_digest: "a".repeat(64),
        receiver_uid: None,
        receiver_version: None,
        marker: None,
    };
    first
        .append_dispatch_audit(&permit, "original-writer", &audit)
        .await
        .unwrap();

    let mut successor = original.clone();
    successor.lease.lease_until_ms = now;
    successor.lease = successor
        .lease
        .take_over("replacement".into(), now)
        .unwrap();
    successor.owner_epoch += 1;
    sandboxes.update_one(doc! {"_id": id.as_str()}, doc! {"$set": {
        "owner_epoch": 2_i64, "op_lease": bson::serialize_to_document(&successor.lease).unwrap(),
    }}).await.unwrap();
    let readback = |context, binding| {
        COLD_CREATE_LEASE.scope(
            context,
            replacement.claimed_named(&allocation, &key, binding, None),
        )
    };
    let permit_row = || replacement.rows.find_one(doc! {"_id": &permit});
    let gate = replacement.gate(&pool.config_sha256).unwrap();
    let gate_row = || replacement.rows.find_one(doc! {"_id": &gate});

    assert!(readback(original, &pool).await.is_err());
    let mut foreign = pool.clone();
    foreign.uid.push_str("-replacement");
    assert!(readback(successor.clone(), &foreign).await.is_err());
    readback(successor.clone(), &pool).await.unwrap();
    let held = permit_row().await.unwrap().unwrap();
    assert_eq!(held.get_i64("named_write_fence").unwrap(), 2);
    assert!(held
        .get_document("dispatch_audit")
        .unwrap()
        .contains_key("pending"));
    assert_eq!(
        gate_row()
            .await
            .unwrap()
            .unwrap()
            .get_i64("active")
            .unwrap(),
        1
    );

    first
        .finish_dispatch_send(&permit, "original-writer", &audit.audit_id, 1)
        .await
        .unwrap();
    first
        .seal_dispatch_audit(&permit, "original-writer", 1)
        .await
        .unwrap();
    for _ in 0..2 {
        readback(successor.clone(), &pool).await.unwrap();
        assert!(permit_row().await.unwrap().is_none());
        assert_eq!(
            gate_row()
                .await
                .unwrap()
                .unwrap()
                .get_i64("active")
                .unwrap(),
            0
        );
    }
    database.drop().await.unwrap();
}
