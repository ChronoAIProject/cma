//! Op 8 boot refusal vs. transient transport loss during runtime assignment.

use super::*;
use crate::store::IMAGE_UPDATE_READS;
use layer2_core::sandbox::SandboxEventKind;

pub(in super::super) async fn run_assignment_refusal_and_transient_retry() {
    Box::pin(run_confirmed_assignment_refusal()).await;
    Box::pin(run_transient_assignment_retry()).await;
}

async fn run_confirmed_assignment_refusal() {
    let (client, db, store) = database().await;
    let store = Arc::new(store);
    let (original, first) = store
        .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
        .await;
    let (rotating, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &first)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&rotating, &first)
        .await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&original, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&original, &agent, false));
    adapter.accept_next_batch_reply();
    adapter.refuse_upgrade.store(true, Ordering::SeqCst);
    let topology = adapter.topology();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        Arc::new(NoopFundingAdapter),
        harness.credentials.clone(),
        custody,
        "test".into(),
    ));
    let events = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    let shard = layer2_core::sandbox_shard_id(original.id.as_str());

    assert_eq!(
        execute_fixture_update(&worker, &store, &first, &effects)
            .await
            .unwrap(),
        Outcome::AwaitingQuiescence
    );
    assert_eq!(adapter.upgrade_attempts.load(Ordering::SeqCst), 1);
    let fencing = store
        .read_admitted_sandbox_operation(&original.id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fencing.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(fencing.attempt, first.attempt);
    assert_eq!(fencing.keys(), first.keys());
    assert_eq!(
        store
            .sandbox_phases("rotating")
            .mark_fencing_rollback(&fencing, None)
            .await
            .unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused),
    );

    adapter.allow_fence.store(true, Ordering::SeqCst);
    assert_eq!(
        execute_fixture_update(&worker, &store, &fencing, &effects)
            .await
            .unwrap(),
        Outcome::RolledBack
    );
    let active = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let prior = original.runtime.as_ref().unwrap();
    let current = active.runtime.as_ref().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.lifecycle.home, original.lifecycle.home);
    assert_eq!(current.runtime_id, prior.runtime_id);
    assert_eq!(current.runtime_version, prior.runtime_version);
    assert_eq!(current.provision_generation, Some(target.generation + 1));
    assert_ne!(current.boot_id, prior.boot_id);
    assert_eq!(
        current.boot_id.as_deref(),
        Some("dddddddddddddddddddddddddddddddd")
    );
    let reopened = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert_eq!(
        reopened.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(reopened.worktree_id, agent.worktree_id);
    assert_eq!(
        reopened.conversation.runtime_generation,
        current.provision_generation
    );
    let settled = store
        .read_settled_image_update(&active)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.operation_id, first.lease.op_id);
    assert_eq!(settled.target_image, TARGET);
    assert_eq!(settled.original_image, prior.runtime_version);
    assert_eq!(settled.actual_image, prior.runtime_version);
    assert!(settled.rollback);
    let after = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    assert_eq!(after.len(), events.len() + 1);
    assert!(matches!(
        &after.last().unwrap().kind,
        SandboxEventKind::StatusChanged {
            from: SandboxStatus::Rotating,
            to: SandboxStatus::Active
        }
    ));
    assert_eq!(adapter.mutations(), (2, 2, 1, 1));
    assert_eq!(adapter.topology(), topology);
    client.database(&db).drop().await.unwrap();
}

async fn run_transient_assignment_retry() {
    let (client, db, store) = database().await;
    let store = Arc::new(store);
    let (original, first) = store
        .seed_worker_image_update_fixture(TARGET, false, "fixture-member")
        .await;
    let (rotating, target) = store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &first)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&rotating, &first)
        .await;
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&original, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&original, &agent, false));
    adapter.accept_next_batch_reply();
    adapter.lose_next_upgrade_reply();
    let topology = adapter.topology();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        Arc::new(NoopFundingAdapter),
        harness.credentials.clone(),
        custody,
        "test".into(),
    ));

    assert_eq!(
        execute_fixture_update(&worker, &store, &first, &effects)
            .await
            .unwrap(),
        Outcome::RetryScheduled
    );
    assert_eq!(adapter.upgrade_attempts.load(Ordering::SeqCst), 1);
    let retry = wait_for_retry(&store, &first).await;
    assert_eq!(retry.lease.phase, OpExecPhase::Executing);
    assert_eq!(retry.attempt, first.attempt + 1);
    assert!(matches!(
        store
            .core()
            .read_anchored_image_rollback(IMAGE_UPDATE_READS, &retry)
            .await,
        Err(SandboxStoreError::Conflict)
    ));

    assert_eq!(
        execute_fixture_update(&worker, &store, &retry, &effects)
            .await
            .unwrap(),
        Outcome::Published
    );
    assert_eq!(adapter.upgrade_attempts.load(Ordering::SeqCst), 2);
    let active = store.get_sandbox(&original.id).await.unwrap().unwrap();
    let current = active.runtime.as_ref().unwrap();
    assert_eq!(active.status, SandboxStatus::Active);
    assert!(active.in_flight_operation().is_none());
    assert_eq!(active.lifecycle.home, original.lifecycle.home);
    assert_eq!(current.runtime_version, TARGET);
    assert_eq!(current.provision_generation, Some(target.generation));
    let reopened = store.get_agent(&agent.id).await.unwrap().unwrap();
    assert_eq!(reopened.status, AgentStatus::Ready);
    assert_eq!(
        reopened.conversation.conversation_id,
        agent.conversation.conversation_id
    );
    assert_eq!(
        reopened.conversation.runtime_generation,
        Some(target.generation)
    );
    let settled = store
        .read_settled_image_update(&active)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(settled.operation_id, first.lease.op_id);
    assert_eq!(settled.actual_image, TARGET);
    assert!(!settled.rollback);
    assert_eq!(adapter.mutations(), (1, 1, 1, 1));
    assert_eq!(adapter.topology(), topology);
    client.database(&db).drop().await.unwrap();
}
