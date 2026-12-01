use super::release_race::{self, ReleaseRace};
use super::{Sandbox, SandboxStatus, TARGET};
use crate::sandbox::worker::{
    execution::{CreatePath, SandboxOperationEffects},
    fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof,
        RollbackCause, TimeoutPersistence,
    },
    lifecycle::{
        reopen_owned::{ReopenAttempt, ReopenAuthority, RetainedReopenBatch},
        support::retained_reopen_agent_mutations,
    },
    SandboxWorker,
};
use crate::sandbox::worker_tests::lifecycle_queue_tests::b3_mongo_contracts::retained_worker;
use crate::sandbox::CredentialMaterial;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use layer2_core::sandbox::agent_io::AgentCommandStore;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::{
    AgentStore, SandboxEventStore, SandboxStore, SandboxStoreError, WorktreeStore,
};
use layer2_core::sandbox::{Agent, AgentStatus, RuntimeBinding};
use layer3_adapter::wire::v4::{AgentProcessPlan, ReopenAgent, RuntimeIdentity};
use layer3_adapter::{
    AdapterError, AgentSlot, ConversationId, ReleasedRuntimeSource, RuntimeHandle, SandboxAdapter,
};
use sha2::{Digest, Sha256};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

type Publication = Pin<Box<dyn Future<Output = Result<Confirmed<()>, SandboxStoreError>> + Send>>;
type Receipt = Box<dyn FnOnce(OperationContext) -> Publication + Send>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverBehavior {
    Normal,
    AdvanceCursorAfterReply,
    Refuse,
}

struct UpdateEffects {
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    material: CredentialMaterial,
    provider: Arc<dyn SandboxAdapter>,
    receiver: RuntimeIdentity,
    behavior: ReceiverBehavior,
}

#[async_trait::async_trait]
impl SandboxOperationEffects for UpdateEffects {
    type Receipt = Receipt;
    type RollbackReceipt = ();

    async fn create(&self, _: &OperationContext, _: CreatePath) -> Result<Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn pause(&self, _: &OperationContext) -> Result<Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn revive(&self, _: &OperationContext) -> Result<Receipt, PhaseBError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn resume_retirement(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        unreachable!("only Op 8 is admitted");
    }

    async fn update_image(&self, ctx: &OperationContext) -> Result<Receipt, PhaseBError> {
        let (_, target) = self
            .store
            .read_image_update_target(ctx)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(target.target_image, TARGET);
        if self.behavior == ReceiverBehavior::Refuse {
            return Err(PhaseBError::Fatal);
        }
        let participants = self
            .store
            .read_image_update_participants(ctx)
            .await
            .unwrap()
            .unwrap();
        let slots = participants
            .slots
            .iter()
            .map(|(agent, worktree)| {
                (
                    agent,
                    ReopenAgent {
                        agent_id: AgentSlot::new(agent.id.to_string()),
                        conversation_id: ConversationId::new(
                            agent.conversation.conversation_id.as_ref().unwrap(),
                        ),
                        cwd: worktree.path.clone(),
                        home: "/home/fixture/agent".into(),
                        launch: AgentProcessPlan {
                            program: "fixture-agent".into(),
                            args: Vec::new(),
                            env: Default::default(),
                        },
                    },
                )
            })
            .collect();
        let now_ms = self
            .store
            .sandbox_phases("rotating")
            .server_time_ms()
            .await
            .unwrap();
        let batch = RetainedReopenBatch::new(
            ReopenAuthority {
                lease: &ctx.lease,
                originating_fence: ctx.lease.originating_fence(),
                owner_epoch: ctx.owner_epoch,
                runtime: self.receiver.clone(),
                attempt: ReopenAttempt::UpdateTarget,
                now_ms,
            },
            self.material.clone().into_runtime_plan(),
            participants.tombstones.clone(),
            slots,
        )
        .unwrap();
        let handle = RuntimeHandle::new(target.original.runtime_id);
        let admitted = batch.dispatch_identity(&handle).unwrap();
        let dispatch = self
            .store
            .record_image_update_fixture_dispatch(
                ctx,
                admitted.runtime_id.clone(),
                self.receiver.clone(),
                admitted.payload_sha256.clone(),
                participants.tombstones,
            )
            .await;
        let output = match batch.send(self.provider.as_ref(), &handle, &admitted).await {
            Err(AdapterError::Unavailable(_)) => {
                return Err(PhaseBError::RetryAfter(Duration::ZERO));
            }
            Err(AdapterError::Rejected(_)) => return Err(PhaseBError::Fatal),
            result => result.unwrap(),
        };
        if self.behavior == ReceiverBehavior::AdvanceCursorAfterReply {
            let [(agent, _)] = participants.slots.as_slice() else {
                panic!("exactly one parked Agent is expected");
            };
            self.store.advance_image_update_fixture_cursor(agent).await;
        }
        let store = self.store.clone();
        let custody = self.custody.clone();
        let material = self.material.clone();
        let receiver = self.receiver.clone();
        let image = target.target_image;
        Ok(Box::new(move |current| {
            Box::pin(async move {
                let bytes = serde_json::to_vec(output.receipt()).unwrap();
                let digest = format!("{:x}", Sha256::digest(bytes));
                let at = layer2_core::now_rfc3339();
                store
                    .publish_image_update_fixture_reopen(
                        &current,
                        &dispatch,
                        &digest,
                        &custody,
                        &material,
                        |mut parent, agents, output_streams| {
                            let lease = parent.in_flight_operation().unwrap();
                            let authority = ReopenAuthority {
                                lease,
                                originating_fence: lease.originating_fence(),
                                owner_epoch: current.owner_epoch,
                                runtime: receiver.clone(),
                                attempt: ReopenAttempt::UpdateTarget,
                                now_ms,
                            };
                            let verified = output
                                .verify_publication(&authority, &handle, &agents)
                                .map_err(|error| match error {
                                    AdapterError::Rejected(_) => SandboxStoreError::Conflict,
                                    other => SandboxStoreError::Corrupt(other.to_string()),
                                })?;
                            let changes = retained_reopen_agent_mutations(
                                &verified,
                                &agents,
                                receiver.generation,
                                &at,
                            )?;
                            let attachments = changes
                                .iter()
                                .filter_map(|change| {
                                    let id = &change.agent.id;
                                    verified
                                        .attachment_identity(id, output_streams.get(id).copied())
                                        .map(|attachment| (id.clone(), attachment))
                                })
                                .collect();
                            parent.runtime = Some(RuntimeBinding {
                                runtime_id: handle.0,
                                runtime_version: image,
                                provision_generation: Some(receiver.generation),
                                boot_id: Some(receiver.boot_id),
                                bound_at: at.clone(),
                            });
                            parent.lifecycle.suspended_runtime = None;
                            parent.transition(SandboxStatus::Active, at, None).unwrap();
                            parent.validate().unwrap();
                            Ok((
                                parent,
                                changes,
                                attachments,
                                verified.acknowledged_tombstones().to_vec(),
                            ))
                        },
                    )
                    .await
            })
        }))
    }

    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        receipt(ctx.clone()).await
    }

    async fn fence_and_confirm(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, ())>, ExecError> {
        assert_eq!(ctx.lease.phase, OpExecPhase::FencingRollback);
        Ok(None)
    }

    async fn commit_phase_r(
        &self,
        _: &OperationContext,
        _: QuiescenceProof,
        _: (),
        _: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        unreachable!("the provider has not yet established target finality");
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
    let command = store.seed_image_update_command(&rotating, &agent).await;
    let command_id = &command.receipt.envelope.command_id;
    let events = store.sandbox_events(&original.id, 0, 200).await.unwrap();
    let custody = Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &db).await);
    let receiver = RuntimeIdentity {
        sandbox_id: original.id.to_string(),
        generation: target.generation,
        home_identity: original
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap(),
        boot_id: "b".repeat(32),
    };
    let adapter = Arc::new(SandboxWorker::retained_reopen_fixture_runtime(
        receiver.clone(),
        true,
    ));
    let worker = retained_worker(store.clone(), adapter.clone()).await;
    let mut effects = UpdateEffects {
        custody: custody.clone(),
        material: store.seed_image_update_custody(&original, &custody).await,
        store: store.clone(),
        provider: adapter.clone(),
        receiver,
        behavior: ReceiverBehavior::Normal,
    };
    let release = ReleaseRace::new(&client, &db).await;
    assert_eq!(release.source.snapshot().agent, TARGET);
    assert_eq!(
        worker
            .execute_admitted(&store, &first, &effects)
            .await
            .unwrap(),
        Outcome::RetryScheduled
    );
    assert_eq!(
        store.get_sandbox(&original.id).await.unwrap(),
        Some(rotating.clone())
    );
    assert_eq!(
        store.get_agent(&agent.id).await.unwrap(),
        Some(agent.clone())
    );
    assert_eq!(
        store.get_command(command_id).await.unwrap(),
        Some(command.clone())
    );
    assert_eq!(
        store.sandbox_events(&original.id, 0, 200).await.unwrap(),
        events
    );
    release.promote_after_refusal().await;
    assert_eq!(
        release.source.refresh().await.unwrap().agent,
        release_race::NEXT
    );
    let retry = store
        .read_admitted_sandbox_operation(
            &original.id,
            layer2_core::sandbox_shard_id(original.id.as_str()),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retry.attempt, first.attempt + 1);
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

    if release_race {
        effects.behavior = ReceiverBehavior::AdvanceCursorAfterReply;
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
        effects.behavior = ReceiverBehavior::Refuse;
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
        let successor = store
            .reassign_image_update_fixture(&retry, &retry.lease.owner_member, retry.owner_epoch)
            .await;
        assert_eq!(successor.keys(), first.keys());
        assert_eq!(successor.attempt, retry.attempt);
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
            Some(effects.receiver.boot_id.as_str())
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
    assert_eq!(
        store.get_worktree(&agent.worktree_id).await.unwrap(),
        Some(worktree)
    );
    assert_eq!(adapter.executions(), 1);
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
