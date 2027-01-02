//! MongoDB fixtures of the retained Revive dispatch.

use crate::sandbox::worker::fenced_timeout::OperationContext;
use crate::store::sandbox_mongo::MongoSandboxStore;
use cma_core_store::guarded::TransitionOutcome;
use cma_core_store::retained_provider_readback::ReviveBatchDispatch;
use layer2_core::sandbox::lifecycle::OpExecPhase;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::doc;

#[path = "dispatch_grant_tests.rs"]
mod grant_tests;

async fn prepared_dispatch_fixture() -> (
    mongodb::Client,
    String,
    MongoSandboxStore,
    Sandbox,
    OperationContext,
    ReviveBatchDispatch,
    layer3_adapter::RuntimeTransitionPermit,
) {
    use crate::sandbox::worker::fenced_timeout::Confirmed;
    use crate::store::sandbox_maintenance::mongo_integration_tests::database;
    use crate::store::sandbox_mongo::{commit_transaction, start_transaction, CommitOutcome};
    use layer3_adapter::{RuntimeHandle, RuntimeTransitionAction, RuntimeTransitionPermit};

    let (client, name, store) = database().await;
    let at = layer2_core::now_rfc3339();
    let target = format!("registry.example/runtime@sha256:{}", "b".repeat(64));
    let (sandbox, _) = store.admit_retained_reopen_slots(&at, &target, None).await;
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    let source = sandbox.retained_runtime_binding().unwrap();
    let recovery = sandbox.retained_home_recovery().unwrap();
    let dispatch = ReviveBatchDispatch {
        runtime_id: source.runtime_id.clone(),
        boot_id: "b".repeat(32),
        home_identity: recovery.home_identity.clone(),
        payload_sha256: "c".repeat(64),
        tombstones: Vec::new(),
    };
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );
    let mut session = client.start_session().await.unwrap();
    start_transaction(&mut session).await.unwrap();
    assert!(matches!(
        store
            .core()
            .stage_revive_batch(&store, &mut session, &sandbox, &ctx, &dispatch)
            .await,
        Ok(TransitionOutcome::Applied)
    ));
    assert!(matches!(
        commit_transaction(&mut session).await,
        CommitOutcome::Committed
    ));
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );

    let native = sandbox
        .lifecycle
        .home
        .as_ref()
        .unwrap()
        .receipt
        .as_ref()
        .unwrap()
        .native_authority
        .as_ref()
        .unwrap();
    let permit = RuntimeTransitionPermit {
        runtime: RuntimeHandle(source.runtime_id.clone()),
        generation: source.provision_generation.unwrap(),
        controller_uid: native.sandbox_uid.clone(),
        resource_version: "fixture-version".into(),
        operation_id: ctx
            .keys()
            .supervisor_operation_key("revive.resume")
            .to_string(),
        action: RuntimeTransitionAction::Resume,
    };
    assert!(matches!(
        store.retained_transition_permit(&ctx, &sandbox, Some(&permit)).await.unwrap(),
        Confirmed::Applied(Some(ref saved)) if saved == &permit
    ));
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        Some(dispatch.clone())
    );
    (client, name, store, sandbox, ctx, dispatch, permit)
}

pub(super) async fn verify_revive_receiver_readback() {
    let (client, name, store, sandbox, ctx, dispatch, permit) = prepared_dispatch_fixture().await;
    for stale in [
        {
            let mut stale = ctx.clone();
            stale.lease.op_fence += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.attempt += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.owner_epoch += 1;
            stale
        },
        {
            let mut stale = ctx.clone();
            stale.lease.phase = OpExecPhase::FencingRollback;
            stale
        },
    ] {
        assert_eq!(
            store.read_revive_receiver_dispatch(&stale).await.unwrap(),
            None
        );
    }
    let filter = doc! {"_id": sandbox.id.as_str()};
    for (field, replacement, original) in [
        (
            "op_revive_dispatch.boot_id",
            "a".repeat(32),
            dispatch.boot_id,
        ),
        (
            "op_revive_dispatch.home_identity",
            "different-home".into(),
            dispatch.home_identity,
        ),
        (
            "op_runtime_transition_permit.operation_id",
            "foreign-operation".into(),
            permit.operation_id,
        ),
    ] {
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {field: replacement}})
            .await
            .unwrap();
        assert_eq!(
            store.read_revive_receiver_dispatch(&ctx).await,
            Err(SandboxStoreError::Conflict)
        );
        store
            .sandboxes
            .update_one(filter.clone(), doc! {"$set": {field: original}})
            .await
            .unwrap();
    }
    store
        .sandboxes
        .update_one(filter, doc! {"$set": {"op_lease.lease_until_ms": 0_i64}})
        .await
        .unwrap();
    assert_eq!(
        store.read_revive_receiver_dispatch(&ctx).await.unwrap(),
        None
    );
    client.database(&name).drop().await.unwrap();
}
