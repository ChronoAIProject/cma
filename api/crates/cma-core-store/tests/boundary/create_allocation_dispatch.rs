use cma_core_store::{
    create_rollback::create_allocation_dispatch::{
        cold_allocation_dispatch, cold_allocation_dispatch_forms,
        journaled_cold_allocation_dispatch, rules::cold_allocation_name_matches,
    },
    CoreStore,
};
use cma_operation_runner::fenced_timeout::{OperationContext, OperationResource, QuiescenceTarget};
use layer2_core::{sandbox::store::SandboxStoreError, SandboxId};
use mongodb::{
    bson::{deserialize_from_document, doc},
    Client,
};

fn context() -> OperationContext {
    OperationContext {
        sandbox_id: SandboxId("sbx-journal".into()),
        resource: OperationResource::Sandbox,
        lease: deserialize_from_document(doc! {
            "op_id": "create-journal",
            "op_kind": "provision_sandbox",
            "op_fence": 8_i64,
            "admitted_fence": 6_i64,
            "owner_member": "member-a",
            "lease_until_ms": 100_i64,
            "deadline_at_ms": 200_i64,
            "phase": "fencing_rollback",
        })
        .unwrap(),
        owner_epoch: 9,
        runtime_generation: 7,
        attempt: 3,
        quiescence_target: QuiescenceTarget::Allocation {
            allocation_id: "sbx-sbx-journal".into(),
            claim: None,
            controller: None,
        },
    }
}

#[test]
fn create_dispatch_markers_retain_origin_and_bson_width() {
    let mut context = context();
    let plain = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
    };
    let journaled = doc! {
        "op_id": "create-journal", "origin_fence": 6_i64,
        "allocation_id": "sbx-sbx-journal", "runtime_generation": 7_i64,
        "provider_post_version": 1_i32,
    };
    assert_eq!(cold_allocation_dispatch(&context).unwrap(), plain);
    assert_eq!(
        journaled_cold_allocation_dispatch(&context).unwrap(),
        journaled
    );
    assert_eq!(
        cold_allocation_dispatch_forms(&context).unwrap(),
        [plain, journaled]
    );
    context.runtime_generation = 0;
    assert!(matches!(
        cold_allocation_dispatch_forms(&context),
        Err(
            layer2_core::sandbox::store::SandboxStoreError::InvalidTransaction(
                "invalid cold allocation dispatch",
            )
        ),
    ));
}

#[test]
fn cold_allocation_names_require_exact_sandbox_identity() {
    let mut context = context();
    context.sandbox_id = SandboxId("sbx-é".into());
    let allocation = layer2_core::operation_keys::DeterministicKeyTree::runtime_allocation_name(
        context.sandbox_id.as_str(),
    );
    assert_eq!(allocation, "sbx-sbx-é");
    assert!(cold_allocation_name_matches(
        "sbx-é".as_bytes(),
        allocation.as_bytes()
    ));
    for wrong in ["sbx-sbx-e", "sbx-sbx-é-extra", "sbx-é", "svc-sbx-é"] {
        assert!(!cold_allocation_name_matches(
            "sbx-é".as_bytes(),
            wrong.as_bytes()
        ));
    }
    assert!(cold_allocation_name_matches(b"", b"sbx-"));
    context.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: allocation,
        claim: None,
        controller: None,
    };
    assert!(cold_allocation_dispatch_forms(&context).is_ok());
    context.quiescence_target = QuiescenceTarget::Allocation {
        allocation_id: "sbx-foreign".into(),
        claim: None,
        controller: None,
    };
    assert!(cold_allocation_dispatch_forms(&context).is_err());
}

#[test]
fn create_dispatch_refuses_context_before_width_and_origin_before_generation() {
    let mut context = context();
    let original_lease = context.lease.clone();
    context.lease = deserialize_from_document(doc! {
        "op_id": "create-journal",
        "op_kind": "provision_sandbox",
        "op_fence": 8_i64,
        "owner_member": "member-a",
        "lease_until_ms": 100_i64,
        "deadline_at_ms": 200_i64,
        "phase": "fencing_rollback",
    })
    .unwrap();
    context.lease.op_fence = u64::MAX;
    context.runtime_generation = u64::MAX;
    context.resource = OperationResource::Agent("agt-foreign".into());
    assert!(matches!(
        cold_allocation_dispatch(&context),
        Err(SandboxStoreError::InvalidTransaction(
            "invalid cold allocation dispatch"
        ))
    ));

    context.resource = OperationResource::Sandbox;
    assert!(matches!(
        journaled_cold_allocation_dispatch(&context),
        Err(SandboxStoreError::Corrupt(ref message)) if message == "origin_fence exceeds the BSON integer range"
    ));
    context.lease = original_lease;
    assert!(matches!(
        cold_allocation_dispatch_forms(&context),
        Err(SandboxStoreError::Corrupt(ref message)) if message == "runtime_generation exceeds the BSON integer range"
    ));
}

#[tokio::test]
async fn journal_binds_the_admitted_cold_allocation() {
    let client = Client::with_uri_str("mongodb://127.0.0.1:1").await.unwrap();
    let store = CoreStore::new(client.database("cold_create_fixture"));
    let mut context = context();
    let (allocation, _) = store.create_allocation_journal(&context).unwrap();
    assert_eq!(allocation.sandbox_id, "sbx-journal");
    assert_eq!(allocation.allocation_id, "sbx-sbx-journal");
    assert_eq!(allocation.operation_id, "create-journal");
    assert_eq!(allocation.originating_fence, 6);
    assert_eq!(allocation.runtime_generation, 7);

    context.lease.op_fence = 5;
    let Err(error) = store.create_allocation_journal(&context) else {
        panic!("journal admitted a fence older than the original operation");
    };
    assert!(matches!(
        error,
        layer3_adapter::AdapterError::Rejected(ref message)
            if message == "Create provider dispatch has no matching durable authority"
    ));
}
