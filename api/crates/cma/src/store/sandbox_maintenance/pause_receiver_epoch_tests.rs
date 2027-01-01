use super::*;
use crate::agent_manager::takeover::{
    receiver_gate_port::ReceiverGatePort, SandboxEpochReceiver as _,
};
use crate::sandbox::worker::fenced_timeout::{OperationContext, QuiescenceTarget};
use crate::store::sandbox_controls::atomic_pause_revive::{RetainedPause, RetainedPauseCause};
use layer2_core::sandbox::store::SandboxStoreError;
use layer3_adapter::owner_protocol::{
    SandboxOwnerConfirmation, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::RuntimeHandle;

async fn seed_retained_operation(store: &MongoSandboxStore) -> Sandbox {
    let now = store
        .sandbox_phases("active")
        .server_time_ms()
        .await
        .unwrap();
    let mut sandbox = MongoSandboxStore::retained_pause_fixture_sandbox();
    let prior = ActiveOpLease::successor(
        None,
        "committed-revive".into(),
        MajorOpKind::ReviveSandbox,
        "retained-member".into(),
        now - 120_000,
    )
    .unwrap();
    sandbox.hydrate_operation_lease(Some(prior.clone()));
    store.create_sandbox(sandbox.clone()).await.unwrap();
    store
        .sandboxes
        .update_one(
            doc! { "_id": sandbox.id.as_str() },
            doc! { "$set": {
                "owner_epoch": 4_i64,
                "op_lease": mongodb::bson::serialize_to_bson(&prior).unwrap(),
            } },
        )
        .await
        .unwrap();
    assert_eq!(
        store.get_sandbox(&sandbox.id).await.unwrap(),
        Some(sandbox.clone())
    );
    sandbox
}

async fn stage_pause<'session>(
    store: &MongoSandboxStore,
    scope: TransactionScope<'session>,
    sandbox: &Sandbox,
    member: &str,
    observed_epoch: u64,
) -> Result<(&'session mut mongodb::ClientSession, Sandbox, ActiveOpLease), UpdateError> {
    let at = layer2_core::now_rfc3339();
    store
        .stage_retained_pause_with_agents(
            scope,
            sandbox,
            RetainedPause {
                operation_id: "restarted-pause",
                owner_member: member,
                owner_epoch: observed_epoch,
                at: &at,
                cause: RetainedPauseCause::Manual,
                notice: None,
            },
        )
        .await
}

/// Must stay in step with `ReceiverTarget::retained_operation`, which the
/// Pause worker challenges on the retained boot.
fn retained_owner(ctx: &OperationContext) -> (RuntimeHandle, SandboxTransportOwner) {
    let QuiescenceTarget::RetainedRuntime {
        runtime_id,
        boot_id,
        home_identity,
    } = &ctx.quiescence_target
    else {
        panic!("Pause must target its retained runtime");
    };
    let owner = SandboxTransportOwner {
        protocol: OWNER_PROTOCOL_VERSION,
        runtime: RuntimeIdentity {
            sandbox_id: ctx.sandbox_id.to_string(),
            generation: ctx.runtime_generation,
            home_identity: home_identity.clone(),
            boot_id: boot_id.clone(),
        },
        instance_id: ctx.lease.owner_member.clone(),
        epoch: ctx.owner_epoch,
    };
    (RuntimeHandle::new(runtime_id.clone()), owner)
}

async fn install(
    port: &ReceiverGatePort,
    handle: &RuntimeHandle,
    owner: &SandboxTransportOwner,
) -> Result<(), SandboxStoreError> {
    let challenge = port.challenge(handle, owner, false).await?;
    port.confirm(
        handle,
        &SandboxOwnerConfirmation {
            owner: challenge.owner,
            nonce: challenge.nonce,
        },
    )
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_pause_advances_ownership_only_for_a_changed_receiver_member() {
    let (client, name, store) = database().await;
    let sandbox = seed_retained_operation(&store).await;
    let filter = doc! { "_id": sandbox.id.as_str() };

    for (member, expected) in [("retained-member", 4), ("restarted-member", 5)] {
        let mut session = client.start_session().await.unwrap();
        let scope = TransactionScope::start(&mut session).await.unwrap();
        let (session, pausing, lease) = stage_pause(&store, scope, &sandbox, member, 4)
            .await
            .unwrap();
        let staged = store
            .sandboxes
            .find_one(filter.clone())
            .session(&mut *session)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(staged.get_i64("owner_epoch").unwrap(), expected);
        assert_eq!(pausing.status, SandboxStatus::Pausing);
        assert_eq!(lease.owner_member, member);

        if member == "restarted-member" {
            session.commit_transaction().await.unwrap();
            let shard = layer2_core::sandbox_shard_id(sandbox.id.as_str());
            let operation = store
                .read_admitted_sandbox_operation(&sandbox.id, shard)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(operation.lease, lease);
            assert_eq!(operation.owner_epoch, 5);
        } else {
            session.abort_transaction().await.unwrap();
        }
    }
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_pause_refuses_a_stale_observed_owner_epoch() {
    let (client, name, store) = database().await;
    let sandbox = seed_retained_operation(&store).await;
    let filter = doc! { "_id": sandbox.id.as_str() };
    let before = store.sandboxes.find_one(filter.clone()).await.unwrap();

    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    assert!(matches!(
        stage_pause(&store, scope, &sandbox, "restarted-member", 3).await,
        Err(UpdateError::Domain(SandboxStoreError::Conflict))
    ));
    session.abort_transaction().await.unwrap();
    assert_eq!(store.sandboxes.find_one(filter).await.unwrap(), before);
    client.database(&name).drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn retained_boot_admits_the_pause_owner_of_a_restarted_member() {
    let (client, name, store) = database().await;
    let sandbox = seed_retained_operation(&store).await;
    let mut session = client.start_session().await.unwrap();
    let scope = TransactionScope::start(&mut session).await.unwrap();
    let (session, _, lease) = stage_pause(&store, scope, &sandbox, "restarted-member", 4)
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let ctx = store
        .read_admitted_sandbox_operation(
            &sandbox.id,
            layer2_core::sandbox_shard_id(sandbox.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ctx.lease, lease);

    let (handle, owner) = retained_owner(&ctx);
    let incumbent = SandboxTransportOwner {
        instance_id: "retained-member".into(),
        epoch: 4,
        ..owner.clone()
    };
    let port = ReceiverGatePort::new(handle.clone());
    install(&port, &handle, &incumbent).await.unwrap();

    let admitted = install(&port, &handle, &owner).await;
    assert!(
        admitted.is_ok(),
        "the retained boot refused the admitted Pause owner: {admitted:?}"
    );
    assert!(port.challenge(&handle, &incumbent, false).await.is_err());
    client.database(&name).drop().await.unwrap();
}
