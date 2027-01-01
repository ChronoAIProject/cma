use super::release_race::{self, ReleaseRace};
use super::{SandboxStatus, TARGET};
use crate::agent_manager::shard_router::DispatchRouting;
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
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
    lifecycle::native_pause_revive::{RetainedPauseReceipt, RetainedReviveBatch},
    with_fixture_receiver_scope, SandboxReceiverCustody, SandboxWorker, SandboxWorkerConfig,
};
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::worker_tests::lifecycle_queue_tests::retained_provider_fixture::retained_fixture_scope;
use crate::sandbox::worker_tests::Harness;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::{
    ImageUpdateEffect, MongoSandboxCredentialStore, MongoSandboxStore, IMAGE_UPDATE_READS,
};
use futures_util::future::LocalBoxFuture;
use layer2_core::agent_ownership::{
    ConfirmedMembership, Member, Membership, MembershipUpdate, WorkScope, PROTOCOL_VERSION,
};
use layer2_core::sandbox::agent_io::AgentCommandStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStore, SandboxEventStore, SandboxStore, SandboxStoreError, WorktreeStore,
};
use layer2_core::sandbox::{Agent, AgentStatus, RuntimeBinding, Sandbox};
use layer3_adapter::owner_protocol::{
    SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
};
use layer3_adapter::wire::v4::RuntimeIdentity;
use layer3_adapter::{ReleasedRuntimeSource, RuntimeHandle};
use std::future::Future;
use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;
use tokio::time::Instant;

#[path = "runtime_update_provider_tests.rs"]
mod provider;
use provider::UpdateRuntime;
#[path = "runtime_update_rollback_tests.rs"]
mod rollback;
pub(super) use rollback::{run_expired_anchor, run_target_suspend_permit_refresh};
#[path = "runtime_update_assignment_refusal_tests.rs"]
mod assignment_refusal;
pub(super) use assignment_refusal::run_assignment_refusal_and_transient_retry;
#[path = "runtime_update_followup_tests.rs"]
mod followup;
#[path = "runtime_update_live_lease_tests.rs"]
mod live_lease;
#[path = "revive_branch_worker_stack_tests.rs"]
mod revive_branch_worker_stack;
pub(super) use followup::run_paused_followup;

struct UpdateEffects(NativeImageUpdate);

struct UpdateFixtureReceiver(MongoSandboxStore);

#[async_trait::async_trait]
impl SandboxReceiverCustody for UpdateFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, claim.lease.owner_member);
        let observed = match claim.lease.op_kind {
            MajorOpKind::UpdateSandboxImage => self
                .0
                .core()
                .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, claim)
                .await?
                .map(|dispatch| (dispatch.runtime_id, dispatch.receiver)),
            MajorOpKind::ReviveSandbox => {
                self.0
                    .read_revive_receiver_dispatch(claim)
                    .await?
                    .map(|dispatch| {
                        (
                            dispatch.runtime_id,
                            RuntimeIdentity {
                                sandbox_id: claim.sandbox_id.to_string(),
                                generation: claim.runtime_generation,
                                home_identity: dispatch.home_identity,
                                boot_id: dispatch.boot_id,
                            },
                        )
                    })
            }
            _ => None,
        };
        Ok(observed.map(|(id, runtime)| {
            SandboxOperationAuthority::Receiver(ConfirmedSandboxReceiver {
                handle: RuntimeHandle::new(id),
                acknowledgement: SandboxOwnerAcknowledgement {
                    owner: SandboxTransportOwner {
                        protocol: OWNER_PROTOCOL_VERSION,
                        runtime,
                        instance_id: claim.lease.owner_member.clone(),
                        epoch: claim.owner_epoch,
                    },
                },
                valid_until: Instant::now() + Duration::from_secs(1),
                lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
            })
        }))
    }
}

fn fixture_placement(ctx: &OperationContext) -> DispatchRouting {
    let member = ctx.lease.owner_member.clone();
    let (router, dispatch) = DispatchRouting::standalone(member.clone());
    let now = Instant::now();
    router
        .replace_membership(
            &MembershipUpdate::Confirmed(ConfirmedMembership {
                sequence: 1,
                routing_generation: 1,
                membership: Membership {
                    now_ms: 0,
                    members: vec![Member {
                        instance_id: member,
                        protocol: PROTOCOL_VERSION,
                        relay_address: "http://example.invalid".into(),
                        expires_at_ms: 120_000,
                        draining: false,
                        owned_agents: 0,
                        max_owned_agents: 1,
                    }],
                },
                sample_started_at: now,
                valid_until: now + Duration::from_secs(120),
            }),
            now,
        )
        .unwrap();
    dispatch
}

async fn in_fixture_placement<F: Future>(
    store: &MongoSandboxStore,
    ctx: &OperationContext,
    effect: F,
) -> F::Output {
    with_fixture_receiver_scope(
        Arc::new(store.clone()),
        ctx,
        fixture_placement(ctx),
        Arc::new(UpdateFixtureReceiver(store.clone())),
        None,
        effect,
    )
    .await
    .expect("persisted provider replay can be read")
    .expect("fixture placement remained current")
}

/// Build the admitted dispatch and its fixture placement in this synchronous
/// frame and pin both on the heap, so the awaiting scenario keeps only a
/// pointer. Boxing inside an async caller would still reserve their
/// construction temporaries in its poll frame.
fn execute_fixture_update<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    ctx: &'a OperationContext,
    effects: &'a UpdateEffects,
) -> LocalBoxFuture<'a, Result<Outcome, ExecError>> {
    Box::pin(in_fixture_placement(
        store,
        ctx,
        Box::pin(worker.execute_admitted(store, ctx, effects)),
    ))
}

/// The placed retained Pause, built and pinned like `execute_fixture_update`.
fn placed_pause<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    pause: &'a OperationContext,
) -> LocalBoxFuture<'a, Result<RetainedPauseReceipt, PhaseBError>> {
    Box::pin(in_fixture_placement(
        store,
        pause,
        Box::pin(worker.execute_retained_pause(store, pause)),
    ))
}

/// The scoped retained Revive effect, built and pinned before the scenario
/// polls it. `effect_store` is the store the effect itself reads through.
fn placed_revive<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    effect_store: &'a MongoSandboxStore,
    revive: &'a OperationContext,
    custody: &'a Arc<MongoSandboxCredentialStore>,
) -> LocalBoxFuture<'a, Result<RetainedReviveBatch, PhaseBError>> {
    Box::pin(retained_fixture_scope(
        store,
        revive,
        "2",
        Box::pin(worker.execute_retained_revive(effect_store, revive, None, custody)),
    ))
}

/// The Revive receipt's ordinary publication, built and pinned likewise.
fn publish_revive<'a>(
    receipt: RetainedReviveBatch,
    store: &'a MongoSandboxStore,
    revive: &'a OperationContext,
    now_ms: i64,
    at: &'a str,
) -> LocalBoxFuture<'a, Result<Confirmed<()>, SandboxStoreError>> {
    Box::pin(receipt.publish(store, revive, now_ms, at))
}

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
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &first)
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
            execute_fixture_update(&worker, &store, &retry, &effects)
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
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, &retry)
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
            execute_fixture_update(&worker, &store, &retry, &effects).await,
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
            execute_fixture_update(&worker, &store, &retry, &effects)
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
        publish_after_lost_ack(LostAck {
            worker: &worker,
            store: &store,
            effects: &effects,
            original: &original,
            first: &first,
            retry: &retry,
            agent: &agent,
            target_original: &target.original,
            target_generation: target.generation,
            home_identity: &home_topology.home_identity,
            events: events.len(),
        })
        .await;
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

/// The lost-acknowledgement successor's inputs, borrowed from `run`.
struct LostAck<'a> {
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    effects: &'a UpdateEffects,
    original: &'a Sandbox,
    first: &'a OperationContext,
    retry: &'a OperationContext,
    agent: &'a Agent,
    target_original: &'a RuntimeBinding,
    target_generation: u64,
    home_identity: &'a str,
    events: usize,
}

/// Start the successor's publication and readback from this synchronous
/// frame, so `run` keeps only a pointer once its retry loop has returned.
fn publish_after_lost_ack(lost: LostAck<'_>) -> LocalBoxFuture<'_, ()> {
    Box::pin(lost_ack_publication(lost))
}

async fn lost_ack_publication(lost: LostAck<'_>) {
    let LostAck {
        worker,
        store,
        effects,
        original,
        first,
        retry,
        agent,
        target_original,
        target_generation,
        home_identity,
        events,
    } = lost;
    let receiver_dispatch = store
        .core()
        .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, retry)
        .await
        .unwrap()
        .expect("the admitted target boot and launch permit survived the lost batch reply");
    assert_eq!(receiver_dispatch.receiver.generation, target_generation);
    assert_eq!(receiver_dispatch.receiver.home_identity, home_identity);
    assert_eq!(receiver_dispatch.runtime_id, target_original.runtime_id);
    assert_ne!(
        Some(&receiver_dispatch.receiver.boot_id),
        target_original.boot_id.as_ref()
    );
    let mut old_attempt = retry.clone();
    old_attempt.attempt -= 1;
    assert!(store
        .core()
        .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &old_attempt)
        .await
        .unwrap()
        .is_none());
    let successor = store
        .reassign_image_update_fixture(retry, &retry.lease.owner_member, retry.owner_epoch)
        .await;
    assert_eq!(successor.keys(), first.keys());
    assert_eq!(successor.attempt, retry.attempt);
    assert!(store
        .core()
        .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, retry)
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        store
            .core()
            .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &successor)
            .await
            .unwrap(),
        Some(receiver_dispatch)
    );
    assert_eq!(
        execute_fixture_update(worker, store, retry, effects)
            .await
            .unwrap(),
        Outcome::StaleFence,
    );
    assert_eq!(
        execute_fixture_update(worker, store, &successor, effects)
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
    assert_eq!(current.provision_generation, Some(target_generation));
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
        Some(target_generation)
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
    assert_eq!(settled.generation, target_generation);
    assert_eq!(settled.write_fence, successor.lease.op_fence);
    assert!(!settled.rollback);
    let after = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    assert_eq!(after.len(), events + 2);
    assert!(matches!(
        &after[events].kind,
        layer2_core::sandbox::SandboxEventKind::StatusChanged {
            from: SandboxStatus::Rotating,
            to: SandboxStatus::Active
        }
    ));
    assert!(matches!(
        &after[events + 1].kind,
        layer2_core::sandbox::SandboxEventKind::Rotated { runtime_version }
            if runtime_version == TARGET
    ));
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

/// Pause and Revive on the updated image from a synchronous constructor, so
/// `run` keeps only a pointer while they execute.
fn verify_pause_and_revive_on_updated_image<'a>(
    worker: &'a SandboxWorker,
    store: &'a MongoSandboxStore,
    custody: &'a Arc<MongoSandboxCredentialStore>,
    active: &'a Sandbox,
    original: &'a Agent,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(pause_and_revive_on_updated_image(
        worker, store, custody, active, original,
    ))
}

async fn pause_and_revive_on_updated_image(
    worker: &SandboxWorker,
    store: &MongoSandboxStore,
    custody: &Arc<MongoSandboxCredentialStore>,
    active: &Sandbox,
    original: &Agent,
) {
    let pause = store.admit_updated_sandbox_pause_fixture(active).await;
    let reply = placed_pause(worker, store, &pause)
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
    let reply = placed_revive(worker, store, store, &revive, custody)
        .await
        .unwrap_or_else(|_| panic!("the retained Home must reopen on the updated image"));
    let now = store
        .sandbox_phases("reviving")
        .server_time_ms()
        .await
        .unwrap();
    assert_eq!(
        publish_revive(reply, store, &revive, now, &layer2_core::now_rfc3339())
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

pub(super) async fn replay_launch_after_takeover() {
    for leg in [
        ImageUpdateEffect::StartTarget,
        ImageUpdateEffect::StartAnchor,
    ] {
        for applied in [false, true] {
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
            let custody =
                Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
            store.seed_image_update_custody(&original, &custody).await;
            let adapter = Arc::new(UpdateRuntime::new(&original, &agent, false));
            let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
            let worker = retained_worker(store.clone(), adapter.clone()).await;
            let effects = || {
                UpdateEffects(NativeImageUpdate::new(
                    store.clone(),
                    adapter.clone(),
                    Arc::new(NoopFundingAdapter),
                    harness.credentials.clone(),
                    custody.clone(),
                    "test".into(),
                ))
            };
            let anchor = matches!(leg, ImageUpdateEffect::StartAnchor);
            let admitted = if anchor {
                adapter.refuse_status.store(true, Ordering::SeqCst);
                assert_eq!(
                    execute_fixture_update(&worker, &store, &first, &effects())
                        .await
                        .unwrap(),
                    Outcome::AwaitingQuiescence,
                );
                adapter.refuse_status.store(false, Ordering::SeqCst);
                adapter.allow_fence.store(true, Ordering::SeqCst);
                store
                    .read_admitted_sandbox_operation(
                        &original.id,
                        layer2_core::sandbox_shard_id(original.id.as_str()),
                    )
                    .await
                    .unwrap()
                    .unwrap()
            } else {
                first.clone()
            };
            if applied {
                adapter.lose_next_upgrade_reply();
            } else {
                adapter.hold_upgrade.store(true, Ordering::SeqCst);
            }
            let expected = if anchor {
                Outcome::AwaitingQuiescence
            } else {
                Outcome::RetryScheduled
            };
            assert_eq!(
                execute_fixture_update(&worker, &store, &admitted, &effects())
                    .await
                    .unwrap(),
                expected
            );
            adapter.hold_upgrade.store(false, Ordering::SeqCst);
            let claim = if anchor {
                admitted
            } else {
                wait_for_retry(&store, &admitted).await
            };
            let Confirmed::Replayed(Some(original_permit)) = store
                .core()
                .image_update_permit(IMAGE_UPDATE_READS, &claim, leg, None)
                .await
                .unwrap()
            else {
                panic!("launch must have a durable permit before receiver publication");
            };
            assert_eq!(
                original_permit.transition.operation_id,
                claim.keys().supervisor_operation_key(leg.key()).as_str()
            );
            assert!(store
                .core()
                .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &claim)
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                adapter.mutations().1,
                usize::from(anchor) + usize::from(applied)
            );
            let successor = store.take_over_image_update_fixture(&claim).await;
            assert_ne!(successor.lease.owner_member, claim.lease.owner_member);
            assert!(successor.lease.op_fence > claim.lease.op_fence);
            assert_eq!(successor.keys(), claim.keys());
            let restarted = SandboxWorker::new(
                harness.worker_dependencies(
                    store.clone(),
                    adapter.clone(),
                    harness.credentials.clone(),
                ),
                SandboxWorkerConfig::new(
                    &successor.lease.owner_member,
                    "test",
                    super::super::runtime_image(),
                    harness.policy.clone(),
                ),
            );
            restarted
                .install_scoped_operations(
                    store.clone(),
                    UpdateFixtureReceiver(store.as_ref().clone()),
                    effects(),
                )
                .unwrap();
            adapter.accept_next_batch_reply();
            let dispatch = fixture_placement(&successor);
            assert_eq!(
                restarted
                    .run_due_in(std::time::SystemTime::now(), &dispatch)
                    .await
                    .unwrap(),
                1
            );
            let active = store.get_sandbox(&original.id).await.unwrap().unwrap();
            assert_eq!(active.status, SandboxStatus::Active);
            assert_eq!(active.lifecycle.home, original.lifecycle.home);
            let runtime = active.runtime.as_ref().unwrap();
            assert_eq!(
                runtime.provision_generation,
                Some(target.generation + u64::from(anchor))
            );
            assert_eq!(
                runtime.runtime_version,
                if anchor {
                    &target.original.runtime_version
                } else {
                    TARGET
                }
            );
            assert_eq!(adapter.mutations().1, 1 + usize::from(anchor));
            assert_eq!(adapter.mutations().3, 1);
            assert_eq!(
                store
                    .get_agent(&agent.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .conversation
                    .conversation_id,
                agent.conversation.conversation_id
            );
            client.database(&db).drop().await.unwrap();
        }
    }
}
