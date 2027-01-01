use super::*;
use crate::dependency_test_support::owner_epoch_contract::{
    admitted_revive, assert_replacement_authorized, seed_owner_epoch,
};

const EPOCH: i64 = 7;

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_manual_revive() {
    use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
    use layer2_core::sandbox::SandboxReviveCause;

    let (client, database, store, sandbox, _, _) = fixture("owner_epoch_manual").await;
    let paused = pause(&store, sandbox).await;
    seed_owner_epoch(&client, &database, &paused, EPOCH).await;
    let mut session = client.start_session().await.unwrap();
    session.start_transaction().await.unwrap();
    store
        .admit_same_image_revive(
            &mut session,
            &paused,
            SameImageRevive {
                operation_id: "fixture-manual-revive",
                owner_member: "fixture-member",
                owner_epoch: EPOCH as u64,
                cause: SandboxReviveCause::ExplicitRequest,
                at: &layer2_core::now_rfc3339(),
                pending_followup_update: None,
            },
        )
        .await
        .unwrap();
    session.commit_transaction().await.unwrap();
    let (previous, next) = admitted_revive(&store, &paused, EPOCH as u64).await;
    client.database(&database).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_workspace_revive() {
    let (client, database, store, sandbox, mut workspace, _) =
        fixture("owner_epoch_workspace").await;
    let paused = pause(&store, sandbox).await;
    seed_owner_epoch(&client, &database, &paused, EPOCH).await;
    workspace.id = WorkspaceId::generate();
    workspace.name = "new-project".into();
    workspace.path = "/home/cma/new-project".into();
    workspace.status = WorkspaceStatus::Preparing;
    workspace.resolved_commit = None;
    workspace.ready_at = None;
    workspace.work = WorkspaceWorkState::new(NOW.into());
    store
        .admit_workspace(WorkspaceAdmission {
            binding: None,
            workspace,
            kind: WorkspaceAdmissionKind::Manual,
            event_at: CHILD_ADMITTED_AT.into(),
        })
        .await
        .unwrap();
    let (previous, next) = admitted_revive(&store, &paused, EPOCH as u64).await;
    client.database(&database).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_agent_revive() {
    let (client, database, store, sandbox, _, mut request) = fixture("owner_epoch_agent").await;
    let paused = pause(&store, sandbox).await;
    seed_owner_epoch(&client, &database, &paused, EPOCH).await;
    request.event_at = CHILD_ADMITTED_AT.into();
    store.admit_agent(request).await.unwrap();
    let (previous, next) = admitted_revive(&store, &paused, EPOCH as u64).await;
    client.database(&database).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set and the layer4-runtime ownership test executable"]
async fn owner_epoch_trigger_revive() {
    let (client, database, store, sandbox, _, mut request) = fixture("owner_epoch_trigger").await;
    let paused = pause(&store, sandbox).await;
    seed_owner_epoch(&client, &database, &paused, EPOCH).await;
    request.origin = AgentOrigin::Trigger {
        trigger_id: "fixture-trigger".into(),
        launch_id: "fixture-launch".into(),
    };
    request.event_at = CHILD_ADMITTED_AT.into();
    store.admit_agent(request).await.unwrap();
    let (previous, next) = admitted_revive(&store, &paused, EPOCH as u64).await;
    client.database(&database).drop().await.unwrap();
    assert_replacement_authorized(previous, next);
}

#[tokio::test]
#[ignore = "requires a disposable MongoDB replica set"]
async fn legacy_revive_requires_authenticated_home_owner_watermark() {
    use crate::store::sandbox_controls::atomic_pause_revive::SameImageRevive;
    use cma_core_store::sandbox_transactions::receiver_incarnation::ReceiverIncarnationTarget;
    use layer2_core::sandbox::SandboxReviveCause;
    use layer3_adapter::owner_protocol::{SandboxOwnerRecord, SandboxOwnerWatermark};

    for durable_epoch in [None, Some(7)] {
        let (client, database, store, sandbox, _, _) = fixture("legacy_owner_epoch").await;
        let paused = pause(&store, sandbox).await;
        let mut session = client.start_session().await.unwrap();
        session.start_transaction().await.unwrap();
        let (reviving, _) = store
            .admit_same_image_revive(
                &mut session,
                &paused,
                SameImageRevive {
                    operation_id: "fixture-legacy-revive",
                    owner_member: "fixture-member",
                    owner_epoch: 0,
                    cause: SandboxReviveCause::ExplicitRequest,
                    at: &layer2_core::now_rfc3339(),
                    pending_followup_update: None,
                },
            )
            .await
            .unwrap();
        session.commit_transaction().await.unwrap();

        let shard = layer2_core::sandbox_shard_id(paused.id.as_str());
        let ctx = store
            .read_admitted_sandbox_operation(&paused.id, shard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(ctx.owner_epoch, 0);
        let source = paused.retained_runtime_binding().unwrap();
        let incumbent = crate::dependency_test_support::owner_epoch_contract::owner(
            &paused,
            &ctx.lease.owner_member,
            durable_epoch.unwrap_or(1),
            source,
        );
        let mut receiver = incumbent.runtime.clone();
        receiver.boot_id = "b".repeat(32);
        receiver.generation = ctx.runtime_generation;
        let reservation = store
            .reserve_receiver_incarnation(
                &ctx,
                ReceiverIncarnationTarget {
                    revision: reviving.revision,
                    runtime_id: &source.runtime_id,
                    generation: ctx.runtime_generation,
                    home_identity: &receiver.home_identity,
                },
            )
            .await
            .unwrap();

        assert!(matches!(
            store
                .bind_receiver_incarnation(&ctx, &reservation, &source.runtime_id, &receiver, None)
                .await,
            Err(SandboxStoreError::Unavailable(_))
        ));
        assert_eq!(
            store
                .read_admitted_sandbox_operation(&paused.id, shard)
                .await
                .unwrap(),
            Some(ctx.clone()),
        );
        let watermark = SandboxOwnerWatermark {
            receiver: receiver.clone(),
            record: if durable_epoch.is_some() {
                SandboxOwnerRecord::Present {
                    owner: incumbent,
                    retired: false,
                }
            } else {
                SandboxOwnerRecord::Absent
            },
        };
        let bound = store
            .bind_receiver_incarnation(
                &ctx,
                &reservation,
                &source.runtime_id,
                &receiver,
                Some(&watermark),
            )
            .await
            .unwrap();
        assert_eq!(bound.epoch, durable_epoch.unwrap_or_default() + 1);
        assert_eq!(bound.runtime, receiver);
        assert_eq!(
            store
                .bind_receiver_incarnation(
                    &ctx,
                    &reservation,
                    &source.runtime_id,
                    &receiver,
                    Some(&watermark)
                )
                .await
                .unwrap(),
            bound,
        );
        let mut different = receiver;
        different.boot_id = "c".repeat(32);
        assert!(matches!(
            store
                .bind_receiver_incarnation(
                    &ctx,
                    &reservation,
                    &source.runtime_id,
                    &different,
                    Some(&watermark)
                )
                .await,
            Err(SandboxStoreError::Conflict)
        ));
        client.database(&database).drop().await.unwrap();
    }
}
