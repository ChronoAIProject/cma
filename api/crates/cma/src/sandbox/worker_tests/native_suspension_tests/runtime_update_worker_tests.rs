use super::release_race::{self, ReleaseRace};
use super::{SandboxStatus, TARGET};
use crate::sandbox::funding::NoopFundingAdapter;
use crate::sandbox::native_image_update::{
    ImageUpdateReceipt, ImageUpdateRollbackReceipt, NativeImageUpdate,
};
use crate::sandbox::worker::{
    execution::{CreatePath, SandboxOperationEffects},
    fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof,
        RollbackCause, TimeoutPersistence,
    },
    SandboxWorker,
};
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::Harness;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::agent_io::AgentCommandStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStore, SandboxEventStore, SandboxStore, SandboxStoreError, WorktreeStore,
};
use layer2_core::sandbox::{Agent, AgentStatus, Sandbox};
use layer3_adapter::ReleasedRuntimeSource;
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

#[path = "runtime_update_provider_tests.rs"]
mod provider;
use provider::UpdateRuntime;
#[path = "runtime_update_rollback_tests.rs"]
mod rollback;
pub(super) use rollback::run_expired_anchor;

struct UpdateEffects(NativeImageUpdate);

#[async_trait::async_trait]
impl SandboxOperationEffects for UpdateEffects {
    type Receipt = ImageUpdateReceipt;
    type RollbackReceipt = ImageUpdateRollbackReceipt;

    async fn create(
        &self,
        _: &OperationContext,
        _: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn pause(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn revive(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn resume_retirement(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn update_image(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        self.0.execute_target(ctx).await
    }

    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
        self.0.fence_and_recover(ctx).await
    }

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.0.commit_target(ctx, receipt).await
    }

    async fn commit_phase_r(
        &self,
        ctx: &OperationContext,
        proof: QuiescenceProof,
        receipt: Self::RollbackReceipt,
        cause: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.0.commit_rollback(ctx, proof, receipt, cause).await
    }
}

pub(super) async fn run(managed_desktop: bool, release_race: bool) {
    let (client, db, store) = database().await;
    let store = Arc::new(store);
    let (original, first) = store
        .seed_worker_image_update_fixture(TARGET, managed_desktop, "fixture-member")
        .await;
    assert_eq!(first.lease.op_kind, MajorOpKind::UpdateSandboxImage);
    assert_eq!(first.lease.phase, OpExecPhase::Executing);
    let (rotating, target) = store
        .read_image_update_target(&first)
        .await
        .unwrap()
        .unwrap();
    let agent = store
        .seed_parked_image_update_agent(&rotating, &first)
        .await;
    let worktree = store
        .get_worktree(&agent.worktree_id)
        .await
        .unwrap()
        .unwrap();
    let command = if release_race {
        Some(store.seed_image_update_command(&rotating, &agent).await)
    } else {
        None
    };
    let events = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    store.seed_image_update_custody(&original, &custody).await;
    let adapter = Arc::new(UpdateRuntime::new(&original, &agent, !release_race));
    let home_topology = adapter.topology();
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let credentials = Harness::new(Vec::new(), 0, Duration::from_secs(60))
        .await
        .credentials;
    let effects = UpdateEffects(NativeImageUpdate::new(
        store.clone(),
        adapter.clone(),
        Arc::new(NoopFundingAdapter),
        credentials,
        custody.clone(),
        "test".into(),
    ));
    let release = ReleaseRace::new(&client, &db).await;
    assert_eq!(release.source.snapshot().agent, TARGET);
    let mut retry = first.clone();
    let transient_count = if release_race { 1 } else { 3 };
    for _ in 0..transient_count {
        assert_eq!(
            worker
                .execute_admitted(&store, &retry, &effects)
                .await
                .unwrap(),
            Outcome::RetryScheduled,
        );
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(rotating.clone())
        );
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap(),
            Some(agent.clone())
        );
        if let Some(command) = &command {
            let id = &command.receipt.envelope.command_id;
            assert_eq!(store.get_command(id).await.unwrap().as_ref(), Some(command));
        }
        assert_eq!(
            store.sandbox_events(&original.id, 0, 200).await.unwrap(),
            events
        );
        retry = wait_for_retry(&store, &retry).await;
    }
    release.promote_after_refusal().await;
    assert_eq!(
        release.source.refresh().await.unwrap().agent,
        release_race::NEXT
    );
    assert_eq!(retry.attempt, first.attempt + transient_count);
    assert_eq!(retry.lease, first.lease);
    assert_eq!(retry.keys(), first.keys());
    assert_eq!(
        store
            .read_image_update_target(&retry)
            .await
            .unwrap()
            .unwrap()
            .1,
        target
    );

    if let Some(command) = command {
        let command_id = &command.receipt.envelope.command_id;
        adapter.move_cursor_on_reply(store.clone(), agent.clone());
        assert!(matches!(
            worker.execute_admitted(&store, &retry, &effects).await,
            Err(ExecError::Store(SandboxStoreError::Conflict))
        ));
        let moved = store.get_agent(&agent.id).await.unwrap().unwrap();
        assert_cursor_only(&agent, &moved);
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(rotating.clone())
        );
        assert_eq!(
            store.get_command(command_id).await.unwrap(),
            Some(command.clone())
        );
        assert_eq!(
            store.sandbox_events(&original.id, 0, 200).await.unwrap(),
            events
        );

        // R1 records the provider refusal while publication waits for finality.
        adapter.refuse_status.store(true, Ordering::SeqCst);
        assert_eq!(
            worker
                .execute_admitted(&store, &retry, &effects)
                .await
                .unwrap(),
            Outcome::AwaitingQuiescence
        );
        let fenced = store
            .read_admitted_sandbox_operation(
                &original.id,
                layer2_core::sandbox_shard_id(original.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(fenced.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(fenced.attempt, retry.attempt);
        assert_eq!(fenced.keys(), retry.keys());
        assert_eq!(
            store
                .sandbox_phases("rotating")
                .mark_fencing_rollback(&fenced, None)
                .await
                .unwrap(),
            Confirmed::Replayed(RollbackCause::EffectRefused),
        );
        let mut expected = rotating;
        expected.hydrate_operation_lease(Some(fenced.lease.clone()));
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(expected)
        );
        assert_eq!(store.get_agent(&agent.id).await.unwrap(), Some(moved));
        assert_eq!(store.get_command(command_id).await.unwrap(), Some(command));
        assert_eq!(
            store.sandbox_events(&original.id, 0, 200).await.unwrap(),
            events
        );
    } else {
        let receiver_dispatch = store
            .read_image_update_receiver_dispatch(&retry)
            .await
            .unwrap()
            .expect("the admitted target boot and launch permit survived the lost batch reply");
        assert_eq!(receiver_dispatch.receiver.generation, target.generation);
        assert_eq!(
            receiver_dispatch.receiver.home_identity,
            home_topology.home_identity
        );
        assert_eq!(receiver_dispatch.runtime_id, target.original.runtime_id);
        assert_ne!(
            Some(&receiver_dispatch.receiver.boot_id),
            target.original.boot_id.as_ref()
        );
        let mut old_attempt = retry.clone();
        old_attempt.attempt -= 1;
        assert!(store
            .read_image_update_receiver_dispatch(&old_attempt)
            .await
            .unwrap()
            .is_none());
        let successor = store
            .reassign_image_update_fixture(&retry, &retry.lease.owner_member, retry.owner_epoch)
            .await;
        assert_eq!(successor.keys(), first.keys());
        assert_eq!(successor.attempt, retry.attempt);
        assert!(store
            .read_image_update_receiver_dispatch(&retry)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            store
                .read_image_update_receiver_dispatch(&successor)
                .await
                .unwrap(),
            Some(receiver_dispatch)
        );
        assert_eq!(
            worker
                .execute_admitted(&store, &retry, &effects)
                .await
                .unwrap(),
            Outcome::StaleFence,
        );
        assert_eq!(
            worker
                .execute_admitted(&store, &successor, &effects)
                .await
                .unwrap(),
            Outcome::Published
        );
        let active = store.get_sandbox(&original.id).await.unwrap().unwrap();
        let prior = original.runtime.as_ref().unwrap();
        let current = active.runtime.as_ref().unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        assert_eq!(active.profile, original.profile);
        assert_eq!(
            active.lifecycle.runtime_image_origin,
            original.lifecycle.runtime_image_origin
        );
        assert_eq!(active.lifecycle.home, original.lifecycle.home);
        assert_eq!(current.runtime_id, prior.runtime_id);
        assert_eq!(current.runtime_version, TARGET);
        assert_eq!(current.provision_generation, Some(target.generation));
        assert!(current.provision_generation > prior.provision_generation);
        assert_ne!(current.boot_id, prior.boot_id);
        assert_eq!(
            current.boot_id.as_deref(),
            Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        );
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
        assert_eq!(reopened.worktree_id, agent.worktree_id);
        assert!(active.in_flight_operation().is_none());
        let settled = store
            .read_settled_image_update(&active)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(settled.operation_id, first.lease.op_id);
        assert_eq!(settled.target_image, TARGET);
        assert_eq!(settled.generation, target.generation);
        assert_eq!(settled.write_fence, successor.lease.op_fence);
        assert!(!settled.rollback);
        assert_eq!(
            store
                .sandbox_events(&original.id, 0, 200)
                .await
                .unwrap()
                .len(),
            events.len() + 1
        );
    }
    assert_eq!(adapter.mutations(), (1, 1, 2, 1));
    if !release_race {
        let active = store.get_sandbox(&original.id).await.unwrap().unwrap();
        verify_pause_and_revive_on_updated_image(&worker, &store, &custody, &active, &agent).await;
    }
    assert_eq!(
        store.get_worktree(&agent.worktree_id).await.unwrap(),
        Some(worktree)
    );
    assert_eq!(adapter.topology(), home_topology);
    client.database(&db).drop().await.unwrap();
}

fn assert_cursor_only(before: &Agent, after: &Agent) {
    assert_eq!(
        after.conversation.last_seq,
        before.conversation.last_seq + 1
    );
    let mut expected = before.clone();
    expected.conversation.last_seq = after.conversation.last_seq;
    assert_eq!(*after, expected);
}

async fn wait_for_retry(
    store: &MongoSandboxStore,
    previous: &OperationContext,
) -> OperationContext {
    let shard = layer2_core::sandbox_shard_id(previous.sandbox_id.as_str());
    tokio::time::timeout(Duration::from_secs(4), async {
        loop {
            if let Some(next) = store
                .read_admitted_sandbox_operation(&previous.sandbox_id, shard)
                .await
                .unwrap()
            {
                assert_eq!(next.attempt, previous.attempt + 1);
                return next;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("Op 8 retry must become discoverable")
}

async fn verify_pause_and_revive_on_updated_image(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    custody: &Arc<MongoSandboxCredentialStore>,
    active: &Sandbox,
    original: &Agent,
) {
    let pause = store.admit_updated_sandbox_pause_fixture(active).await;
    let reply = worker
        .execute_retained_pause(store, &pause)
        .await
        .unwrap_or_else(|_| panic!("the updated runtime must accept retained Pause"));
    assert_eq!(
        worker
            .publish_admitted_pause(store, &pause, reply, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let paused = store.get_sandbox(&active.id).await.unwrap().unwrap();
    assert_eq!(paused.status, SandboxStatus::Paused);
    assert_eq!(paused.lifecycle.home, active.lifecycle.home);
    assert_eq!(
        paused.retained_runtime_binding().unwrap().runtime_version,
        TARGET
    );
    verify_same_image_revive(worker, store, custody, &paused, original, TARGET, &pause).await;
}

async fn verify_same_image_revive(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    custody: &Arc<MongoSandboxCredentialStore>,
    paused: &Sandbox,
    original: &Agent,
    image: &str,
    previous: &OperationContext,
) {
    let revive = store
        .admit_updated_sandbox_revive_fixture(
            paused,
            &previous.lease.owner_member,
            previous.owner_epoch,
        )
        .await;
    let reply = worker
        .execute_retained_revive(store, &revive, None, custody)
        .await
        .unwrap_or_else(|_| panic!("the retained Home must reopen on the updated image"));
    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    assert_eq!(
        reply
            .publish(store, &revive, now, &layer2_core::now_rfc3339())
            .await
            .unwrap(),
        Confirmed::Applied(()),
    );
    let active_again = store.get_sandbox(&paused.id).await.unwrap().unwrap();
    assert_eq!(active_again.status, SandboxStatus::Active);
    assert_eq!(active_again.lifecycle.home, paused.lifecycle.home);
    assert_eq!(
        active_again.runtime.as_ref().unwrap().runtime_version,
        image
    );
    let agent = store.get_agent(&original.id).await.unwrap().unwrap();
    assert_eq!(agent.status, AgentStatus::Ready);
    assert_eq!(
        agent.conversation.conversation_id,
        original.conversation.conversation_id
    );
    assert_eq!(agent.worktree_id, original.worktree_id);
}
