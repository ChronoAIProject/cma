use super::*;
use layer2_core::SandboxId;

#[tokio::test]
async fn live_and_returning_post_bson_diverge_after_takeover() {
    let client = mongodb::Client::with_uri_str("mongodb://127.0.0.1:1")
        .await
        .unwrap();
    let mut journal = MongoAllocationDispatch {
        sandboxes: client
            .database("cold_create_fixture")
            .collection("sandboxes"),
        context: OperationContext {
            sandbox_id: SandboxId("sbx-journal".into()),
            resource: OperationResource::Sandbox,
            lease: bson::deserialize_from_document(doc! {
                "op_id": "create-journal",
                "op_kind": "provision_sandbox",
                "op_fence": 6_i64,
                "owner_member": "member-a",
                "lease_until_ms": 100_i64,
                "deadline_at_ms": 200_i64,
                "phase": "executing",
            })
            .unwrap(),
            owner_epoch: 2,
            runtime_generation: 7,
            attempt: 3,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "sbx-sbx-journal".into(),
                claim: None,
                controller: None,
            },
        },
    };

    let marker = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
        "provider_post_version": 1_i32,
    };
    let expected_receipt = doc! {
        "_id": "sbx-journal",
        "$and": [
            {"$expr": {"$eq": ["$status", "provisioning"]}},
            {"$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker.clone()}]}},
            {"$expr": {"$eq": ["$op_lease.op_id", {"$literal": "create-journal"}]}},
        ],
    };
    assert_eq!(journal.receipt_authority().unwrap(), expected_receipt);

    let original_live = journal.authority().unwrap();
    let original_terms = original_live.get_array("$and").unwrap();
    let original_phase = original_terms[0].as_document().unwrap();
    assert_eq!(original_phase.get_i64("op_lease.op_fence").unwrap(), 6);
    assert_eq!(
        original_phase.get_str("op_lease.phase").unwrap(),
        "executing"
    );

    journal.context.lease = bson::deserialize_from_document(doc! {
        "op_id": "create-journal",
        "op_kind": "provision_sandbox",
        "op_fence": 8_i64,
        "admitted_fence": 6_i64,
        "owner_member": "member-b",
        "lease_until_ms": 150_i64,
        "deadline_at_ms": 200_i64,
        "phase": "fencing_rollback",
    })
    .unwrap();
    journal.context.owner_epoch = 3;
    journal.context.attempt = 4;

    let successor_live = journal.authority().unwrap();
    let successor_terms = successor_live.get_array("$and").unwrap();
    assert_eq!(successor_terms.len(), 2);
    assert_eq!(
        successor_terms[1],
        bson::Bson::Document(doc! {
            "$expr": {"$eq": ["$op_create_allocation_dispatch", {"$literal": marker}]}
        })
    );
    assert_eq!(original_terms[1], successor_terms[1]);
    let successor_phase = successor_terms[0].as_document().unwrap();
    assert_eq!(successor_phase.get_str("_id").unwrap(), "sbx-journal");
    assert_eq!(successor_phase.get_str("status").unwrap(), "provisioning");
    assert_eq!(successor_phase.get_i64("op_lease.op_fence").unwrap(), 8);
    assert_eq!(
        successor_phase.get_str("op_lease.owner_member").unwrap(),
        "member-b"
    );
    assert_eq!(
        successor_phase.get_str("op_lease.phase").unwrap(),
        "fencing_rollback"
    );
    assert_eq!(successor_phase.get_i64("owner_epoch").unwrap(), 3);
    assert_eq!(
        successor_phase.get_document("op_attempt").unwrap(),
        &doc! { "$eq": 4_i64 }
    );
    let guards = successor_phase
        .get_document("$expr")
        .unwrap()
        .get_array("$and")
        .unwrap();
    assert_eq!(
        guards.last(),
        Some(&bson::Bson::Document(doc! {
            "$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}],
        }))
    );
    assert_eq!(journal.receipt_authority().unwrap(), expected_receipt);
    journal.context.lease.op_id = "create-other".into();
    let other_receipt = journal.receipt_authority().unwrap();
    let terms = other_receipt.get_array("$and").unwrap();
    assert_eq!(
        terms[2],
        bson::Bson::Document(doc! {
            "$expr": {"$eq": ["$op_lease.op_id", {"$literal": "create-other"}]}
        })
    );
    assert_ne!(terms[1], expected_receipt.get_array("$and").unwrap()[1]);

    journal.context.resource = OperationResource::Agent("agt-foreign".into());
    for result in [journal.authority(), journal.receipt_authority()] {
        assert!(matches!(
            result,
            Err(AdapterError::Rejected(ref message))
                if message == "Create provider dispatch has no matching durable authority"
        ));
    }
}
