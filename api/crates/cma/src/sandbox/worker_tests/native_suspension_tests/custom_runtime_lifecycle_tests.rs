use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, Outcome, RollbackCause, TimeoutPersistence,
};
use crate::sandbox::worker_tests::native_suspension_tests::runtime_update_tests::worker_fixture::MigrationRuntime;
use crate::store::sandbox_maintenance::mongo_integration_tests::database;
use crate::store::IMAGE_UPDATE_READS;
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use futures_util::TryStreamExt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind};
use layer2_core::sandbox::store::{
    runtime_migration_now_ms, AgentLogStore, RuntimeActivityCoverage, RuntimeActivityObservation,
    RuntimeActivityProof, RuntimeActivitySourceContext, RuntimeMigrationAdmissionBasis,
    RuntimeMigrationClearance, SandboxCustomRuntimeMigrationAdmission,
    SandboxLifecycleCommandDisposition, SandboxLifecycleCommandResult, SandboxMaintenanceStore,
    SandboxRuntimeActivityObservationStore, SandboxStore, WorktreeStore, RUNTIME_ACTIVITY_QUIET_MS,
};
use layer2_core::sandbox::{
    Agent, AgentLogKind, RuntimeActivityVerifier, RuntimeMigrationAuthority,
    RuntimeMigrationAuthorityEntry, RuntimeMigrationIdentity, RuntimeMigrationPolicy,
    RuntimeMigrationTarget, Workspace, Worktree, WorktreeStatus,
};
use mongodb::bson::{self, doc, Document};
use mongodb::change_stream::event::ChangeStreamEvent;
use mongodb::change_stream::ChangeStream;
use mongodb::options::FullDocumentType;

const POLICY: &str = "fixture-qualified-custom-policy";

struct ConfiguredAuthority(RuntimeMigrationPolicy);

#[async_trait::async_trait]
impl RuntimeMigrationAuthority for ConfiguredAuthority {
    fn policy(&self) -> &RuntimeMigrationPolicy {
        &self.0
    }

    async fn resolve(
        &self,
        _: &SandboxId,
    ) -> Result<RuntimeMigrationAuthorityEntry, SandboxStoreError> {
        panic!("typed admission and replay cannot reload the authority bundle")
    }
}

struct CustomMongo {
    db: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    original: Sandbox,
    agent: Agent,
    workspace: Workspace,
    worktree: Worktree,
    activity: RuntimeActivitySourceContext,
}

impl CustomMongo {
    async fn new() -> Self {
        let (client, name, store) = database().await;
        let db = client.database(&name);
        db.create_collection("agent_log_heads").await.unwrap();
        store.install_sandbox_admission_routing_fixture().unwrap();
        let store = Arc::new(store.with_managed_runtime_version(image('c')));
        let mut original = MongoSandboxStore::retained_pause_fixture_sandbox();
        original.profile.content.runtime_image = Some(image('a'));
        original.profile.digest =
            layer2_core::profiles::content_digest(&original.profile.content).unwrap();
        assert_eq!(
            original.runtime.as_ref().unwrap().runtime_version,
            image('a')
        );
        store.create_sandbox(original.clone()).await.unwrap();
        let seeded = db
            .collection::<Document>("sandboxes")
            .update_one(
                doc! {"_id": original.id.as_str()},
                doc! {"$set": {"owner_epoch": 1_i64}},
            )
            .await
            .unwrap();
        assert_eq!(seeded.matched_count, 1);

        let now = SystemTime::now();
        let mut agent = lifecycle_queue_tests::ready_agent(&original, now);
        let generation = original
            .runtime
            .as_ref()
            .unwrap()
            .provision_generation
            .unwrap();
        agent.conversation.runtime_generation = Some(generation);
        let workspace = lifecycle_recovery_tests::workspace_for(&agent, now);
        let worktree = Worktree {
            id: agent.worktree_id.clone(),
            workspace_id: workspace.id.clone(),
            sandbox_id: original.id.clone(),
            owner: original.owner.clone(),
            name: "wt-1".into(),
            path: format!("{}/.worktrees/wt-1", workspace.path),
            branch: "cma/wt-1".into(),
            base_commit: "a".repeat(40),
            status: WorktreeStatus::Ready,
            agent_id: Some(agent.id.clone()),
            revision: 1,
        };
        store.create_workspace(workspace.clone()).await.unwrap();
        store.create_worktree(worktree.clone()).await.unwrap();
        store.create_agent(agent.clone()).await.unwrap();
        store
            .append_agent_log(
                &agent.id,
                rfc3339_at(now),
                AgentLogKind::ConversationOpened {
                    conversation_id: agent.conversation.conversation_id.clone().unwrap(),
                    runtime_generation: generation,
                },
            )
            .await
            .unwrap();
        let agent = store.get_agent(&agent.id).await.unwrap().unwrap();
        let custody =
            Arc::new(MongoSandboxStore::retained_revive_fixture_custody(&client, &name).await);
        store.seed_image_update_custody(&original, &custody).await;
        let activity = RuntimeActivitySourceContext {
            source_id: "mongo-activity-fixture".into(),
            adapter_version: "1".into(),
            policy_id: POLICY.into(),
            producer_id: "test".into(),
            database_id: name,
            api_image: "test".into(),
            source_revision: "test".into(),
            process_incarnation: layer2_core::sandbox::runtime_desktop_process_incarnation().into(),
            serving_processes: 1,
            replica_mode: false,
            clock_uncertainty_ms: 0,
            coverage: RuntimeActivityCoverage::MonotonicWritersV1,
        };
        Self {
            db,
            store,
            custody,
            original,
            agent,
            workspace,
            worktree,
            activity,
        }
    }

    async fn stored(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.original.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn child(&self) -> Agent {
        self.store.get_agent(&self.agent.id).await.unwrap().unwrap()
    }

    async fn claim(&self) -> OperationContext {
        self.store
            .read_admitted_sandbox_operation(
                &self.original.id,
                layer2_core::sandbox_shard_id(self.original.id.as_str()),
            )
            .await
            .unwrap()
            .unwrap()
    }

    async fn admission(
        &self,
        current: &Sandbox,
        target: char,
    ) -> SandboxCustomRuntimeMigrationAdmission {
        let clearance = if current.status == SandboxStatus::Paused {
            RuntimeMigrationClearance::Paused
        } else {
            let RuntimeActivityObservation::Snapshot(final_observation) = self
                .store
                .observe_runtime_activity(&current.id, &self.activity)
                .await
                .unwrap()
            else {
                panic!("the live Mongo activity snapshot must cover the fixture")
            };
            let mut initial = (*final_observation).clone();
            // Backdate the test-only initial timestamp. The final vector and
            // watermark are captured from Mongo and revalidated at admission.
            initial.capture_started_at_ms -= RUNTIME_ACTIVITY_QUIET_MS;
            initial.capture_completed_at_ms = initial.capture_started_at_ms;
            RuntimeMigrationClearance::Observed {
                proof: Box::new(RuntimeActivityProof {
                    schema_version: 1,
                    initial,
                    final_observation: *final_observation,
                }),
            }
        };
        let now = runtime_migration_now_ms().unwrap();
        let migration = request(current, target);
        SandboxCustomRuntimeMigrationAdmission {
            basis: RuntimeMigrationAdmissionBasis {
                authority_id: format!("fixture-authority-{target}"),
                policy_id: POLICY.into(),
                request_key: migration.request_key.clone(),
                identity: RuntimeMigrationIdentity::capture(current).unwrap(),
                authority_issued_at_ms: now,
                authority_expires_at_ms: now + 30_000,
                approved_target: migration.target_image.clone(),
                source_runtime: current.retained_runtime_binding().cloned(),
                clearance,
                admitted_at: layer2_core::now_rfc3339(),
                previous_request_keys: vec![],
                earlier_admissions: vec![],
            },
            migration,
            expected_current_revision: current.revision,
            restart_failed: false,
        }
    }

    async fn admit(
        &self,
        admission: SandboxCustomRuntimeMigrationAdmission,
    ) -> Result<Sandbox, SandboxStoreError> {
        let scope = vec![self.original.id.clone()];
        let policy = RuntimeMigrationPolicy {
            schema_version: 1,
            policy_id: POLICY.into(),
            deployment_id: "local-mongo-fixture".into(),
            scoped_sandboxes: scope.clone(),
            targets: vec![RuntimeMigrationTarget {
                repository: "registry.example/runtime".into(),
                image: admission.basis.approved_target.clone(),
            }],
            qualified_sources: vec![self.activity.clone()],
        };
        let verifier =
            RuntimeActivityVerifier::new(self.store.clone(), Some(self.activity.clone()), scope);
        (*self.store)
            .clone()
            .with_runtime_migration_authority(
                Arc::new(ConfiguredAuthority(policy)),
                Arc::new(verifier),
                true,
            )
            .admit_custom_runtime_migration(admission)
            .await
    }

    async fn runtime(&self, active: &Sandbox) -> MigrationRuntime {
        MigrationRuntime::new(
            self.store.clone(),
            self.custody.clone(),
            active,
            &self.agent,
        )
        .await
    }

    async fn paused_update(
        &self,
        runtime: &MigrationRuntime,
        admission: SandboxCustomRuntimeMigrationAdmission,
    ) -> (Sandbox, OperationContext) {
        let reviving = self.admit(admission.clone()).await.unwrap();
        let revive = self.claim().await;
        assert_eq!(reviving.status, SandboxStatus::Reviving);
        assert_executing(&reviving, &revive, MajorOpKind::ReviveSandbox);
        assert_eq!(
            reviving.pending_followup_update(),
            Some(admission.migration.target_image.as_str())
        );
        assert_eq!(
            reviving.effective_custom_runtime_image(),
            Some(admission.migration.expected_image.as_str())
        );
        assert_eq!(self.admit(admission.clone()).await.unwrap(), reviving);
        let parked = self.child().await;
        assert_eq!(parked.status, AgentStatus::Paused);
        assert!(parked.operation_fence() > 0);
        // The publisher immediately admits Op 8 once Op 7 commits. Capture
        // the Sandbox and Agent as they were at the Op 7 commit.
        let mut sandbox =
            watch_revive_publication(&self.db, "sandboxes", reviving.id.as_str(), "active").await;
        let mut child =
            watch_revive_publication(&self.db, "agents", parked.id.as_str(), "ready").await;
        runtime.accept_batch_reply();
        let rotating = runtime.revive(&revive).await;
        let (sandbox, child) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::try_join!(sandbox.try_next(), child.try_next())
        })
        .await
        .expect("both committed Op 7 changes must reach the streams")
        .unwrap();
        let sandbox = sandbox.expect("Op 7 Sandbox post-image");
        let child = child.expect("Op 7 Agent post-image");
        let publication_time = sandbox.cluster_time.expect("Op 7 commit timestamp");
        assert_eq!(child.cluster_time, Some(publication_time));
        let sandbox = sandbox.full_document.unwrap();
        let child = child.full_document.unwrap();
        let mut active: Sandbox =
            bson::deserialize_from_document(sandbox.get_document("record").unwrap().clone())
                .unwrap();
        assert_eq!(active.status, SandboxStatus::Active);
        let published_lease: ActiveOpLease =
            bson::deserialize_from_document(sandbox.get_document("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(published_lease, revive.lease);
        active.hydrate_operation_lease(Some(published_lease));
        assert!(active.in_flight_operation().is_none());
        let reopened: Agent =
            bson::deserialize_from_document(child.get_document("record").unwrap().clone()).unwrap();
        assert_eq!(reopened.status, AgentStatus::Ready);
        assert!(reopened.work.is_settled());
        let child_lease: ActiveOpLease =
            bson::deserialize_from_document(child.get_document("op_lease").unwrap().clone())
                .unwrap();
        assert_eq!(Some(&child_lease), parked.operation_lease());
        assert_eq!(child_lease.op_fence, parked.operation_fence());
        assert_eq!(
            child.get_document("agent_settled_operation").unwrap(),
            &doc! {
                "operation_id": &child_lease.op_id,
                "op_fence": i64::try_from(child_lease.op_fence).unwrap(),
                "observation_generation": i64::try_from(reopened.revision).unwrap(),
            }
        );
        assert_eq!(
            active.runtime.as_ref().unwrap().runtime_version,
            admission.migration.expected_image
        );
        let pending_target = sandbox.get_str("pending_followup_update").unwrap();
        assert_eq!(Some(pending_target), reviving.pending_followup_update());
        active
            .hydrate_pending_followup_update(Some(pending_target.to_owned()))
            .unwrap();
        let update = self.claim().await;
        assert_ne!(update.lease.op_id, revive.lease.op_id);
        assert_eq!(update.lease.op_fence, revive.lease.op_fence + 1);
        assert_eq!(rotating.status, SandboxStatus::Rotating);
        assert_executing(&rotating, &update, MajorOpKind::UpdateSandboxImage);
        let (persisted, target) = self
            .store
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, &update)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(persisted, rotating);
        assert_eq!(persisted.pending_followup_update(), None);
        assert_eq!(Some(&target.original), active.runtime.as_ref());
        assert_eq!(target.target_image, pending_target);
        assert_eq!(self.admit(admission).await.unwrap(), rotating);
        assert_eq!(self.claim().await, update);
        (active, update)
    }

    async fn assert_lineage(&self, current: &Sandbox, expected: char) {
        assert_eq!(current.profile, self.original.profile);
        assert_eq!(current.lifecycle.home, self.original.lifecycle.home);
        assert_eq!(
            current.effective_custom_runtime_image(),
            Some(image(expected).as_str())
        );
        let binding = current.retained_runtime_binding().unwrap();
        assert_eq!(binding.runtime_version, image(expected));
        assert_eq!(
            binding.runtime_id,
            self.original.runtime.as_ref().unwrap().runtime_id
        );
        let restored = self.child().await;
        assert_eq!(restored.status, AgentStatus::Ready);
        assert_eq!(
            restored.conversation.conversation_id,
            self.agent.conversation.conversation_id
        );
        assert_eq!(restored.worktree_id, self.agent.worktree_id);
        assert_eq!(restored.workspace_id, self.agent.workspace_id);
        let page = PageRequest::default();
        let workspaces = self
            .store
            .list_workspaces(&current.id, &page)
            .await
            .unwrap();
        assert_eq!(
            workspaces.items.as_slice(),
            std::slice::from_ref(&self.workspace)
        );
        assert!(workspaces.next.is_none());
        let worktrees = self
            .store
            .list_worktrees(&self.workspace.id, &page)
            .await
            .unwrap();
        assert_eq!(
            worktrees.items.as_slice(),
            std::slice::from_ref(&self.worktree)
        );
        assert!(worktrees.next.is_none());
    }
}

async fn watch_revive_publication(
    db: &mongodb::Database,
    name: &str,
    id: &str,
    status: &str,
) -> ChangeStream<ChangeStreamEvent<Document>> {
    db.run_command(doc! {
        "collMod": name,
        "changeStreamPreAndPostImages": { "enabled": true },
    })
    .await
    .unwrap();
    db.collection::<Document>(name)
        .watch()
        .pipeline([doc! { "$match": { "documentKey._id": id, "fullDocument.status": status } }])
        .full_document(FullDocumentType::Required)
        .await
        .unwrap()
}

fn assert_executing(sandbox: &Sandbox, context: &OperationContext, kind: MajorOpKind) {
    assert_eq!(sandbox.in_flight_operation(), Some(&context.lease));
    assert_eq!(context.lease.op_kind, kind);
    assert_eq!(context.lease.phase, OpExecPhase::Executing);
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_runtime_supported_paused_migration_preserves_home_and_conversation_after_lost_ack()
{
    let f = Box::pin(CustomMongo::new()).await;
    let source = f.runtime(&f.original).await;
    let topology = source.topology();
    let (paused, _) = source.pause(&f.original).await;
    let (active, update) = f
        .paused_update(&source, f.admission(&paused, 'b').await)
        .await;
    let rotating = f.stored().await;
    assert_eq!(rotating.status, SandboxStatus::Rotating);
    assert_executing(&rotating, &update, MajorOpKind::UpdateSandboxImage);
    assert_eq!(rotating.profile, f.original.profile);
    assert_eq!(rotating.lifecycle.home, f.original.lifecycle.home);
    assert_eq!(
        rotating.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        sandbox_spec(&rotating, "test").unwrap().runtime_image,
        Some(image('a'))
    );

    // Seed the Op 8 provider from the durable Op 7 boot. Keep the same
    // provider across every Op 8 retry so a lost reply exercises exact replay.
    let runtime = f.runtime(&active).await;
    assert_eq!(runtime.topology(), topology);
    runtime.lose_launch_reply();
    assert_eq!(runtime.update(&update).await, Outcome::RetryScheduled);
    let retry = runtime.retry(&update).await;
    assert_eq!(retry.lease, update.lease);
    assert_eq!(retry.keys(), update.keys());
    assert_eq!(runtime.update(&retry).await, Outcome::RetryScheduled);
    let next = runtime.retry(&retry).await;
    let dispatch = f
        .store
        .core()
        .read_image_update_receiver_dispatch(IMAGE_UPDATE_READS, &next)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(dispatch.receiver.generation, next.runtime_generation);
    assert_eq!(
        dispatch.receiver.home_identity,
        active
            .lifecycle
            .home
            .as_ref()
            .unwrap()
            .attachment()
            .unwrap()
            .identity()
            .unwrap()
    );
    assert_eq!(
        dispatch.runtime_id,
        f.original.runtime.as_ref().unwrap().runtime_id
    );
    assert_ne!(
        Some(dispatch.receiver.boot_id.as_str()),
        active.runtime.as_ref().unwrap().boot_id.as_deref()
    );
    let awaiting_publication = f.stored().await;
    assert_eq!(awaiting_publication, rotating);
    assert!(awaiting_publication
        .lifecycle
        .custom_runtime
        .as_ref()
        .unwrap()
        .completed_at
        .is_none());
    assert_eq!(
        awaiting_publication.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(
        f.store
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, &next)
            .await
            .unwrap()
            .unwrap()
            .1
            .target_image,
        image('b')
    );
    assert_eq!(runtime.update(&next).await, Outcome::Published);
    assert_eq!(runtime.mutations(), (1, 1, 2, 1));
    let published = f.stored().await;
    assert_eq!(published.status, SandboxStatus::Active);
    assert!(published.failure.is_none());
    assert!(published
        .lifecycle
        .custom_runtime
        .as_ref()
        .unwrap()
        .completed_at
        .is_some());
    f.assert_lineage(&published, 'b').await;
    let (paused, pause) = runtime.pause(&published).await;
    assert_eq!(pause.lease.op_kind, MajorOpKind::PauseSandbox);
    assert_eq!(pause.lease.phase, OpExecPhase::Executing);
    assert_ne!(pause.lease.op_id, update.lease.op_id);
    assert!(pause.lease.op_fence > update.lease.op_fence);
    assert_eq!(
        paused.retained_runtime_binding().unwrap().runtime_version,
        image('b')
    );
    let revive = f
        .store
        .admit_updated_sandbox_revive_fixture(&paused, &pause.lease.owner_member, pause.owner_epoch)
        .await;
    let resumed = runtime.revive(&revive).await;
    f.assert_lineage(&resumed, 'b').await;
    assert_eq!(runtime.topology(), topology);
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_runtime_second_migration_and_child_resume_use_effective_pin_with_changed_default() {
    let f = Box::pin(CustomMongo::new()).await;
    let source = f.runtime(&f.original).await;
    let (paused, _) = source.pause(&f.original).await;
    let first = f.admission(&paused, 'b').await;
    let (active, update) = f.paused_update(&source, first.clone()).await;
    let runtime = f.runtime(&active).await;
    runtime.accept_batch_reply();
    assert_eq!(runtime.update(&update).await, Outcome::Published);
    let first_complete = f.stored().await;
    f.assert_lineage(&first_complete, 'b').await;
    let (paused, _) = runtime.pause(&first_complete).await;
    let second = f.admission(&paused, 'd').await;
    assert_eq!(second.migration.expected_image, image('b'));
    assert_eq!(second.migration.origin, first.migration.origin);
    let (active, update) = f.paused_update(&runtime, second).await;
    let before_stale_replay = f.stored().await;
    assert!(matches!(
        f.admit(first).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(f.stored().await, before_stale_replay);
    let runtime = f.runtime(&active).await;
    runtime.accept_batch_reply();
    assert_eq!(runtime.update(&update).await, Outcome::Published);
    let second_complete = f.stored().await;
    f.assert_lineage(&second_complete, 'd').await;
    let (paused, _) = runtime.pause(&second_complete).await;
    let command = SandboxLifecycleCommand::revive(
        paused.id.clone(),
        paused.owner.clone(),
        layer2_core::now_rfc3339(),
        SandboxReviveCause::AgentMessage,
    )
    .at_revision(paused.revision);
    let SandboxLifecycleCommandResult::Accepted(outcome) =
        f.store.schedule_sandbox_lifecycle(command).await.unwrap()
    else {
        panic!("the AgentMessage must admit a numbered Revive");
    };
    assert_eq!(
        outcome.disposition,
        SandboxLifecycleCommandDisposition::Scheduled
    );
    assert_eq!(outcome.sandbox.status, SandboxStatus::Reviving);
    assert_eq!(
        outcome
            .sandbox
            .retained_runtime_binding()
            .unwrap()
            .runtime_version,
        image('d')
    );
    let revive = f.claim().await;
    assert_executing(&outcome.sandbox, &revive, MajorOpKind::ReviveSandbox);
    let resumed = runtime.revive(&revive).await;
    f.assert_lineage(&resumed, 'd').await;
    assert_eq!(f.store.released_runtime().agent, image('c'));
    let mut managed_request = resumed.clone();
    assert!(managed_request
        .request_runtime_update(image('c'), false, layer2_core::now_rfc3339())
        .is_err());
    assert_eq!(managed_request, resumed);
    let retained = crate::sandbox::runtime_attachment::retained_runtime_request(
        &resumed,
        resumed.runtime.as_ref().unwrap(),
        "test",
    )
    .unwrap();
    assert_eq!(retained.expected_image, Some(image('d')));
    assert_eq!(retained.spec.runtime_image, Some(image('d')));
    f.db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn custom_runtime_active_migration_failed_restart_keeps_exact_target_phase_and_conversation()
{
    let f = Box::pin(CustomMongo::new()).await;
    let runtime = f.runtime(&f.original).await;
    let topology = runtime.topology();
    let history = f.store.agent_log(&f.agent.id, 0, 100).await.unwrap();
    let original_admission = f.admission(&f.original, 'b').await;
    let admitted = f.admit(original_admission.clone()).await.unwrap();
    let claim = f.claim().await;
    assert_executing(&admitted, &claim, MajorOpKind::UpdateSandboxImage);
    let (_, target) = f
        .store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &claim)
        .await
        .unwrap()
        .unwrap();
    runtime.hold_launch(true);
    assert_eq!(runtime.update(&claim).await, Outcome::RetryScheduled);
    let failed = f.stored().await;
    assert_eq!(failed, admitted);
    assert_eq!(
        failed.effective_custom_runtime_image(),
        Some(image('a').as_str())
    );
    assert_eq!(failed.profile, f.original.profile);
    assert_eq!(failed.lifecycle.home, f.original.lifecycle.home);
    // The admitted Op 8 is active work, so a second quiet observation cannot
    // qualify it. The request-key comparison must refuse a changed target
    // before consulting new activity evidence.
    let mut retarget = original_admission.clone();
    retarget.expected_current_revision = failed.revision;
    retarget.basis.identity = RuntimeMigrationIdentity::capture(&failed).unwrap();
    retarget.migration.target_image = image('d');
    retarget.basis.approved_target = image('d');
    retarget.basis.authority_id = "fixture-restart-authority-b".into();
    retarget.restart_failed = true;
    assert!(matches!(
        f.admit(retarget).await,
        Err(SandboxStoreError::Conflict)
    ));
    assert_eq!(f.stored().await, failed);
    assert_eq!(f.admit(original_admission.clone()).await.unwrap(), failed);
    let restarted = runtime.restart().await;
    let retry = restarted.retry(&claim).await;
    assert_executing(&failed, &retry, MajorOpKind::UpdateSandboxImage);
    assert_eq!(retry.lease, claim.lease);
    assert_eq!(retry.keys(), claim.keys());
    assert_eq!(
        f.store
            .core()
            .read_image_update_target(IMAGE_UPDATE_READS, &retry)
            .await
            .unwrap()
            .unwrap()
            .1,
        target
    );
    restarted.hold_launch(false);
    restarted.refuse_status(true);
    assert_eq!(restarted.update(&retry).await, Outcome::AwaitingQuiescence);

    let rollback = f.claim().await;
    assert_eq!(rollback.lease.op_id, retry.lease.op_id);
    assert_eq!(rollback.lease.op_fence, retry.lease.op_fence);
    assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);
    let parked = f.child().await;
    let child_lease = parked.operation_lease().unwrap();
    assert_eq!(child_lease.op_id, rollback.lease.op_id);
    assert_eq!(child_lease.op_kind, MajorOpKind::UpdateSandboxImage);
    let phases = f.store.sandbox_phases("rotating");
    assert_eq!(
        phases.mark_fencing_rollback(&rollback, None).await.unwrap(),
        Confirmed::Replayed(RollbackCause::EffectRefused)
    );
    restarted.refuse_status(false);
    restarted.allow_rollback();
    restarted.accept_batch_reply();
    Box::pin(restarted.assert_rollback_refuses_wrong_child_operation(&f.db, &rollback, &parked))
        .await;
    assert_eq!(restarted.update(&rollback).await, Outcome::RolledBack);
    let recovered = f.stored().await;
    assert_eq!(recovered.status, SandboxStatus::Active);
    assert!(recovered.in_flight_operation().is_none());
    assert_eq!(recovered.operation_lease(), Some(&rollback.lease));
    let failure = recovered.runtime_update_request().unwrap();
    assert_eq!(failure.target_version, target.target_image);
    assert!(failure.failure.is_some());
    assert!(failure.completed_at.is_none());
    let settlement = f
        .store
        .read_settled_image_update(&recovered)
        .await
        .unwrap()
        .unwrap();
    assert!(settlement.rollback);
    assert_eq!(settlement.operation_id, rollback.lease.op_id);
    assert_eq!(settlement.origin_fence, retry.lease.originating_fence());
    assert_eq!(settlement.write_fence, rollback.lease.op_fence);
    assert_eq!(settlement.request_id, target.request_id);
    assert_eq!(settlement.target_image, target.target_image);
    assert_eq!(settlement.actual_image, image('a'));
    let reopened = f.child().await;
    assert!(reopened.work.is_settled());
    assert_eq!(reopened.operation_fence(), parked.operation_fence());
    f.assert_lineage(&recovered, 'a').await;

    let mut restart = f.admission(&recovered, 'b').await;
    restart.migration = original_admission.migration;
    restart.basis.authority_id = "fixture-restart-authority-b".into();
    restart.restart_failed = true;
    let admitted_restart = f.admit(restart.clone()).await.unwrap();
    let successor = f.claim().await;
    assert_executing(
        &admitted_restart,
        &successor,
        MajorOpKind::UpdateSandboxImage,
    );
    assert_ne!(successor.lease.op_id, rollback.lease.op_id);
    assert_eq!(successor.lease.op_fence, rollback.lease.op_fence + 1);
    assert_eq!(admitted_restart.profile, f.original.profile);
    assert_eq!(admitted_restart.lifecycle.home, f.original.lifecycle.home);
    let migration = admitted_restart.lifecycle.custom_runtime.as_ref().unwrap();
    assert_eq!(migration.migration, restart.migration);
    assert_eq!(migration.effective_image, image('a'));
    assert!(admitted_restart
        .runtime_update_request()
        .unwrap()
        .failure
        .is_none());

    let (_, successor_target) = f
        .store
        .core()
        .read_image_update_target(IMAGE_UPDATE_READS, &successor)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(successor_target.target_image, target.target_image);
    assert_eq!(
        successor_target.original,
        *recovered.runtime.as_ref().unwrap()
    );
    assert_eq!(
        successor_target.origin_fence,
        successor.lease.originating_fence()
    );
    assert_eq!(
        phases
            .schedule_retry(&retry, retry.lease.deadline_at_ms)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(f.admit(restart).await.unwrap(), admitted_restart);
    assert_eq!(f.stored().await, admitted_restart);
    assert_eq!(f.claim().await, successor);

    let successor_runtime = f.runtime(&recovered).await;
    successor_runtime.accept_batch_reply();
    assert_eq!(
        successor_runtime.update(&successor).await,
        Outcome::Published
    );
    let restored = f.stored().await;
    f.assert_lineage(&restored, 'b').await;
    assert_eq!(restarted.topology(), topology);
    assert_eq!(successor_runtime.topology(), topology);
    let final_history = f.store.agent_log(&f.agent.id, 0, 100).await.unwrap();
    assert!(final_history.starts_with(&history));
    f.db.drop().await.unwrap();
}
