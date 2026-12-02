use super::*;
use crate::sandbox::native_retire::original_native_runtime_id;
use crate::store::bindings::insert_retained_binding_fixture;
use crate::store::sandbox_maintenance::mongo_integration_tests::{insert_agent, ready_agent};
use crate::store::sandbox_mongo_integration_tests::native_home_fixture::native_home;
use crate::store::sandbox_operator_mongo_integration_tests::sandbox;
use futures_util::TryStreamExt as _;
use layer2_core::sandbox::binding::{
    BindingAdmissionFence, BindingState, BindingStore, BindingWork,
};
use layer2_core::sandbox::store::{
    AgentStore, BindingSandboxRetirementRole, SandboxStore, SandboxTransactionStore,
};
use layer2_core::sandbox::AgentStatus;
use std::collections::BTreeMap;

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn binding_retirement_refuses_changed_custody_and_replays_the_exact_seal() {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = store
        .enable_agent_ownership("fixture-binding-retirer".into())
        .await
        .unwrap();
    let (mut binding, _) = insert_retained_binding_fixture(&database).await;
    let at = layer2_core::now_rfc3339();
    let revision = binding.revision;
    binding.state = BindingState::Retired;
    binding.work = BindingWork::RetireCurrentConversations;
    binding.advance_revision(at.clone()).unwrap();
    store
        .save_binding(Some(revision), binding.clone())
        .await
        .unwrap();
    let mut parent = sandbox(
        binding.sandbox_id.as_str(),
        binding.owner.as_str(),
        "binding-retirement-fixture",
        SandboxStatus::Active,
        "fixture-image",
    );
    parent.credential.source = binding.credential_source();
    // The seal checks that the recorded Home covers the active runtime.
    let home = native_home(&parent.id);
    let runtime = parent.runtime.as_mut().unwrap();
    runtime.runtime_id = original_native_runtime_id(&home).unwrap();
    runtime.runtime_version = home
        .native_pool
        .as_ref()
        .unwrap()
        .request
        .pool
        .spec
        .image
        .uri
        .clone();
    parent.lifecycle.home = Some(Box::new(home));
    store.create_sandbox(parent.clone()).await.unwrap();
    let child = ready_agent(&parent, "agt_binding_retirement");
    insert_agent(&store, &child, &at).await;

    let target = layer2_core::profiles::content_digest(&(
        &binding.binding_id,
        "current",
        binding.generation,
        &parent.id,
    ))
    .unwrap();
    let original_request = BindingSandboxRetirement {
        binding: BindingAdmissionFence::environment(&binding),
        role: BindingSandboxRetirementRole::Current,
        sandbox: store.get_sandbox(&parent.id).await.unwrap().unwrap(),
        operation_id: layer2_core::DeterministicKeyTree::ingress_scope_key(
            parent.owner.as_str(),
            "binding-retire-sandbox",
            &target,
        ),
        requested_at: at.clone(),
    };
    let revision = binding.revision;
    binding.work = BindingWork::RetireCurrentSandbox;
    binding.advance_revision(at).unwrap();
    store
        .save_binding(Some(revision), binding.clone())
        .await
        .unwrap();
    let before = custody_rows(&database).await;
    assert_eq!(
        store.retire_binding_sandbox(&original_request).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(custody_rows(&database).await, before);
    let current = BindingSandboxRetirement {
        binding: BindingAdmissionFence::environment(&binding),
        ..original_request
    };
    let wrong_role = BindingSandboxRetirement {
        role: BindingSandboxRetirementRole::Previous,
        ..current.clone()
    };
    assert_eq!(
        store.retire_binding_sandbox(&wrong_role).await,
        Err(SandboxStoreError::Conflict)
    );
    assert_eq!(custody_rows(&database).await, before);

    let sealed = store.retire_binding_sandbox(&current).await.unwrap();
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    let lease = sealed.in_flight_operation().unwrap();
    assert_eq!(lease.op_id, current.operation_id);
    assert_eq!(lease.op_fence, 1);
    assert_eq!(
        store.get_agent(&child.id).await.unwrap().unwrap().status,
        AgentStatus::Deleted
    );
    let mut expected = custody_rows(&database).await;
    assert_eq!(
        store.retire_binding_sandbox(&current).await.unwrap(),
        sealed
    );
    let bindings = expected.get_mut("provider_bindings").unwrap();
    let [binding] = bindings.as_mut_slice() else {
        panic!("one original Binding must remain after the seal");
    };
    let fence = binding.get_i64("admission_fence").unwrap();
    binding.insert("admission_fence", fence.checked_add(1).unwrap());
    assert_eq!(custody_rows(&database).await, expected);
    database.drop().await.unwrap();
}

async fn custody_rows(database: &mongodb::Database) -> BTreeMap<&'static str, Vec<Document>> {
    let mut result = BTreeMap::new();
    for name in [
        "provider_bindings",
        "sandboxes",
        "agents",
        "workspaces",
        "worktrees",
        "outbox_debts",
        "sandbox_admissions",
        "sandbox_events",
    ] {
        let rows = database
            .collection::<Document>(name)
            .find(doc! {})
            .sort(doc! {"_id": 1})
            .await
            .unwrap()
            .try_collect()
            .await
            .unwrap();
        result.insert(name, rows);
    }
    result
}
