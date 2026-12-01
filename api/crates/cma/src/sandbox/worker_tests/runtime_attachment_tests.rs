use super::*;

fn replica(harness: &Harness) -> Arc<dyn SandboxAdapter> {
    let mut spec = CodexSandboxSpec::default();
    spec.deployment.image.uri = "registry.example/runtime:next".into();
    Arc::new(CodexAdapter::with_backend(harness.backend.clone(), spec))
}

async fn bind_fixture_runtime(harness: &Harness) -> (Sandbox, RuntimeHandle) {
    let mut sandbox = harness.create().await;
    let spec = crate::sandbox::runtime_mapping::sandbox_spec(&sandbox, "test").unwrap();
    let generation = 1;
    let request = layer3_adapter::RuntimeProvisionRequest::new(generation, spec);
    let handle = harness.adapter.provision_runtime(&request).await.unwrap();
    sandbox.runtime = Some(layer2_core::sandbox::RuntimeBinding {
        runtime_id: handle.0.clone(),
        runtime_version: runtime_image(),
        provision_generation: Some(generation),
        boot_id: None,
        bound_at: sandbox.created_at.clone(),
    });
    sandbox.lifecycle.runtime_generation_high_water = generation;
    (sandbox, handle)
}

#[tokio::test]
async fn another_replica_attaches_the_exact_binding_without_inventory_reconciliation() {
    use crate::sandbox::runtime_attachment::inspect_bound_runtime;

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let adapter = replica(&harness);
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    let (sandbox, handle) = bind_fixture_runtime(&harness).await;
    let result = inspect_bound_runtime(adapter.as_ref(), &sandbox, "test")
        .await
        .unwrap();
    assert_eq!(result.0, handle);
    assert_eq!(sandbox.runtime.as_ref().unwrap().runtime_id, handle.0);
    assert_eq!(adapter.runtime_inventory().await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_missing_bound_runtime_does_not_allocate_or_publish_failure() {
    use crate::sandbox::runtime_attachment::inspect_bound_runtime;

    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let (sandbox, handle) = bind_fixture_runtime(&harness).await;
    harness.adapter.teardown(&handle).await.unwrap();
    let adapter = replica(&harness);
    let binding = sandbox.runtime.clone();
    assert!(matches!(
        inspect_bound_runtime(adapter.as_ref(), &sandbox, "test").await,
        Err(layer3_adapter::AdapterError::Unavailable(_)),
    ));
    assert!(adapter.runtime_inventory().await.unwrap().is_empty());
    assert_eq!(sandbox.runtime, binding);
    assert_eq!(sandbox.status, SandboxStatus::Provisioning);
    assert!(sandbox.failure.is_none());
}

pub(super) mod fenced_rollback {
    use super::{Arc, SystemTime};
    use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
    use crate::sandbox::worker::execution::{CreatePath, SandboxOperationEffects};
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof,
        RollbackCause,
    };
    use crate::sandbox::worker::SandboxReceiverCustody;
    use crate::sandbox::worker_tests::harness::fenced_mongo::{allocation_proof, Fixture};
    use crate::store::MongoSandboxStore;
    use futures_util::FutureExt as _;
    use layer2_core::agent_ownership::{
        ConfirmedMembership, Member, Membership, MembershipUpdate, WorkScope, PROTOCOL_VERSION,
    };
    use layer2_core::operation_keys::DerivedOpKey;
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::sandbox_shard_id;
    use mongodb::bson::doc;
    use std::time::Duration;
    use tokio::sync::Notify;
    use tokio::time::Instant;

    const BEFORE_R3: &str = "fixture stopped after quiescence proof";

    enum ProviderState {
        PodPresent,
        QuiescentBeforeRestart,
        Quiescent,
    }

    struct TimedOutRevive {
        store: MongoSandboxStore,
        action: DerivedOpKey,
        provider: ProviderState,
    }

    impl TimedOutRevive {
        fn new(fixture: &Fixture, provider: ProviderState) -> Self {
            Self {
                store: fixture.store.clone(),
                action: fixture.ctx.quiescence_key(),
                provider,
            }
        }
    }

    pub(in crate::sandbox::worker_tests) fn unused_revive_effects(
        fixture: &Fixture,
    ) -> impl SandboxOperationEffects + 'static {
        TimedOutRevive::new(fixture, ProviderState::PodPresent)
    }

    #[async_trait::async_trait]
    impl SandboxOperationEffects for TimedOutRevive {
        type Receipt = ();
        type RollbackReceipt = ();

        async fn create(&self, _: &OperationContext, _: CreatePath) -> Result<(), PhaseBError> {
            panic!("unexpected creation");
        }
        async fn pause(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("unexpected pause");
        }
        async fn revive(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("expired revive must not issue effects");
        }
        async fn update_image(&self, _: &OperationContext) -> Result<(), PhaseBError> {
            panic!("unexpected update");
        }
        async fn resume_retirement(
            &self,
            _: &OperationContext,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("unexpected retirement");
        }
        async fn fence_and_confirm(
            &self,
            ctx: &OperationContext,
        ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
            let observed = read_operation(&self.store, ctx).await;
            assert_eq!(observed.lease.phase, OpExecPhase::FencingRollback);
            assert_eq!(observed.lease.op_fence, ctx.lease.op_fence);
            assert_eq!(ctx.quiescence_key(), self.action);
            Ok(allocation_proof(
                ctx,
                usize::from(matches!(self.provider, ProviderState::PodPresent)),
            )
            .map(|proof| (proof, ())))
        }
        async fn commit_phase_c(
            &self,
            _: &OperationContext,
            _: (),
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("expired revive must not publish successful completion");
        }
        async fn commit_phase_r(
            &self,
            ctx: &OperationContext,
            proof: QuiescenceProof,
            _: Self::RollbackReceipt,
            cause: RollbackCause,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            assert!(proof.matches(ctx));
            assert_eq!(cause, RollbackCause::Deadline);
            if matches!(self.provider, ProviderState::QuiescentBeforeRestart) {
                return Err(SandboxStoreError::Unavailable(BEFORE_R3.into()));
            }
            self.store
                .sandbox_phases("reviving")
                .commit_rollback_phase(ctx, proof, cause, doc! { "$set": { "status": "paused" } })
                .await
        }
    }

    pub(in crate::sandbox::worker_tests) async fn assert_elapsed_waits_for_pods(fixture: &Fixture) {
        let worker = fixture.worker().await;
        let wake = &fixture.store.sandbox_admitted;
        let mut effects = TimedOutRevive::new(fixture, ProviderState::PodPresent);
        let outcome = worker
            .execute_admitted(&fixture.store, &fixture.ctx, &effects)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::AwaitingQuiescence);
        assert!(wake.notified().now_or_never().is_none());
        let mut rollback = fixture.ctx.clone();
        rollback.lease = fixture.read_lease().await;
        assert_eq!(rollback.lease.op_fence, fixture.ctx.lease.op_fence);
        assert_eq!(
            rollback.lease.deadline_at_ms,
            fixture.ctx.lease.deadline_at_ms
        );
        assert_eq!(rollback.lease.phase, OpExecPhase::FencingRollback);

        effects.provider = ProviderState::Quiescent;
        let outcome = worker
            .execute_admitted(&fixture.store, &rollback, &effects)
            .await
            .unwrap();
        assert_eq!(outcome, Outcome::RolledBack);
        assert!(wake.notified().now_or_never().is_some());
        let row = fixture
            .rows
            .find_one(doc! { "_id": rollback.resource_id() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "paused");
        assert_eq!(
            row.get_document("record")
                .unwrap()
                .get_str("status")
                .unwrap(),
            "paused"
        );
    }

    struct ConfirmedFixtureReceiver;

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for ConfirmedFixtureReceiver {
        async fn confirm_epoch(
            &self,
            scope: &WorkScope<'_>,
            incumbent: &OperationContext,
        ) -> Result<Option<u64>, SandboxStoreError> {
            assert_eq!(scope.member_instance_id, incumbent.lease.owner_member);
            Ok(Some(incumbent.owner_epoch))
        }
    }

    async fn read_operation(store: &MongoSandboxStore, ctx: &OperationContext) -> OperationContext {
        store
            .read_admitted_sandbox_operation(&ctx.sandbox_id, sandbox_shard_id(ctx.resource_id()))
            .await
            .unwrap()
            .unwrap()
    }

    async fn reopen(fixture: &Fixture) -> Fixture {
        let uri =
            std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set is required");
        let client = mongodb::Client::with_uri_str(uri).await.unwrap();
        let namespace = fixture.rows.namespace();
        let store = MongoSandboxStore::open(&client, &namespace.db)
            .await
            .unwrap();
        let rows = client.database(&namespace.db).collection(&namespace.coll);
        Fixture {
            client,
            store,
            rows,
            ctx: fixture.ctx.clone(),
            now_ms: fixture.now_ms,
        }
    }

    fn routing(fixture: &Fixture, member: &str) -> (Arc<ShardRouter>, DispatchRouting) {
        let (router, routing) = DispatchRouting::standalone(member.to_owned());
        let now = Instant::now();
        router
            .replace_membership(
                &MembershipUpdate::Confirmed(ConfirmedMembership {
                    sequence: 1,
                    routing_generation: 1,
                    membership: Membership {
                        now_ms: fixture.now_ms,
                        members: vec![Member {
                            instance_id: member.to_owned(),
                            protocol: PROTOCOL_VERSION,
                            relay_address: "http://example.invalid".into(),
                            expires_at_ms: fixture.now_ms + 120_000,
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
        (router, routing)
    }

    async fn installed_worker(
        fixture: &Fixture,
        provider: ProviderState,
    ) -> Arc<crate::sandbox::worker::SandboxWorker> {
        let worker = fixture.worker().await;
        worker
            .install_scoped_operations(
                Arc::new(fixture.store.clone()),
                ConfirmedFixtureReceiver,
                TimedOutRevive::new(fixture, provider),
            )
            .unwrap();
        worker
    }

    pub(crate) async fn exercise_scoped_sandbox_discovery_after_lost_wake() {
        use crate::sandbox::scheduler::SandboxScheduler;
        use crate::sandbox::worker_tests::harness::fenced_mongo::LeaseTiming;
        use tokio::sync::watch;

        let admitted = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ElapsedBudget).await;
        let independent = reopen(&admitted).await;
        let (_, routing) = routing(&independent, &independent.ctx.lease.owner_member);
        let worker = installed_worker(&independent, ProviderState::Quiescent).await;
        let (shutdown, receiver) = watch::channel(false);
        let scheduler = SandboxScheduler::new(worker, routing).spawn(receiver);

        let key = doc! { "_id": admitted.ctx.resource_id() };
        let swept = tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let row = admitted.rows.find_one(key.clone()).await.unwrap().unwrap();
                if row.get_str("status").ok() == Some("paused") {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        shutdown.send(true).unwrap();
        scheduler.await.unwrap();
        let row = swept.expect("a periodic sweep must discover the admitted operation");
        assert_eq!(
            row.get_str("op_committed_phase").unwrap(),
            "fencing_rollback"
        );
        assert_eq!(
            admitted.read_lease().await.op_fence,
            admitted.ctx.lease.op_fence
        );
        assert!(row.contains_key("op_terminal_result"));
        admitted.drop_database().await;
    }

    pub(in crate::sandbox::worker_tests) async fn assert_restarts_through_scoped_worker(
        fixture: &Fixture,
    ) {
        let (_, routing) = routing(fixture, &fixture.ctx.lease.owner_member);
        let worker = installed_worker(fixture, ProviderState::PodPresent).await;
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        drop(worker);
        let after_r1 = read_operation(&fixture.store, &fixture.ctx).await;
        assert_eq!(after_r1.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(after_r1.lease.op_fence, fixture.ctx.lease.op_fence);
        assert_eq!(
            fixture
                .store
                .sandbox_phases("reviving")
                .commit_success_phase(&fixture.ctx, doc! { "$set": { "status": "active" } })
                .await
                .unwrap(),
            Confirmed::Superseded
        );

        let after_restart = reopen(fixture).await;
        let worker = installed_worker(&after_restart, ProviderState::QuiescentBeforeRestart).await;
        assert_eq!(
            worker.run_due_in(SystemTime::now(), &routing).await,
            Err(SandboxStoreError::Unavailable(BEFORE_R3.into()))
        );
        drop(worker);
        let after_r2 = read_operation(&after_restart.store, &fixture.ctx).await;
        assert_eq!(after_r2.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(after_r2.quiescence_key(), after_r1.quiescence_key());
        drop(after_restart);

        let publication = reopen(fixture).await;
        let worker = installed_worker(&publication, ProviderState::Quiescent).await;
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            0
        );
        let row = publication
            .rows
            .find_one(doc! { "_id": fixture.ctx.resource_id() })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.get_str("status").unwrap(), "paused");
        assert_eq!(
            row.get_str("op_committed_phase").unwrap(),
            "fencing_rollback"
        );
        let published = publication.read_lease().await;
        assert_eq!(published.deadline_at_ms, fixture.ctx.lease.deadline_at_ms);
        assert_eq!(
            published.effect_keys(fixture.ctx.resource_id()),
            fixture.ctx.keys()
        );

        let mut committed = fixture.ctx.clone();
        committed.lease = published;
        assert_eq!(
            publication
                .store
                .sandbox_phases("reviving")
                .commit_rollback_phase(
                    &committed,
                    allocation_proof(&committed, 0).unwrap(),
                    RollbackCause::Deadline,
                    doc! { "$set": { "status": "paused" } }
                )
                .await
                .unwrap(),
            Confirmed::Replayed(())
        );
    }

    struct WaitingReceiver {
        store: MongoSandboxStore,
        entered: Arc<Notify>,
        release: Arc<Notify>,
    }

    #[async_trait::async_trait]
    impl SandboxReceiverCustody for WaitingReceiver {
        async fn confirm_epoch(
            &self,
            scope: &WorkScope<'_>,
            claim: &OperationContext,
        ) -> Result<Option<u64>, SandboxStoreError> {
            assert_eq!(scope.member_instance_id, claim.lease.owner_member);
            assert_eq!(read_operation(&self.store, claim).await, *claim);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(Some(claim.owner_epoch))
        }
    }

    pub(in crate::sandbox::worker_tests) async fn assert_withdrawn_placement_blocks_receiver_effects(
        fixture: &Fixture,
    ) {
        let successor_member = "fixture-successor";
        let (router, routing) = routing(fixture, successor_member);
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let worker = fixture.worker().await;
        worker
            .install_scoped_operations(
                Arc::new(fixture.store.clone()),
                WaitingReceiver {
                    store: fixture.store.clone(),
                    entered: entered.clone(),
                    release: release.clone(),
                },
                TimedOutRevive::new(fixture, ProviderState::PodPresent),
            )
            .unwrap();
        let (result, reserved) =
            tokio::join!(worker.run_due_in(SystemTime::now(), &routing), async {
                tokio::time::timeout(Duration::from_secs(10), entered.notified())
                    .await
                    .unwrap();
                let reserved = read_operation(&fixture.store, &fixture.ctx).await;
                assert_eq!(reserved.lease.op_fence, fixture.ctx.lease.op_fence + 1);
                assert_eq!(reserved.lease.owner_member, successor_member);
                assert_eq!(reserved.owner_epoch, fixture.ctx.owner_epoch + 1);
                assert_eq!(reserved.lease.op_id, fixture.ctx.lease.op_id);
                assert_eq!(
                    reserved.lease.deadline_at_ms,
                    fixture.ctx.lease.deadline_at_ms
                );
                assert_eq!(reserved.keys(), fixture.ctx.keys());
                router.drain();
                release.notify_one();
                reserved
            });
        assert_eq!(result.unwrap(), 0);
        assert_eq!(read_operation(&fixture.store, &fixture.ctx).await, reserved);
        assert_eq!(
            worker
                .run_due_in(SystemTime::now(), &routing)
                .await
                .unwrap(),
            0
        );
        assert_eq!(fixture.read_lease().await, reserved.lease);
    }
}

mod timeout_proof_tests {
    use crate::sandbox::worker::fenced_timeout::*;
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::SandboxStoreError;
    use layer2_core::SandboxId;

    #[test]
    fn pause_cancellation_requires_the_original_ready_runtime_and_closed_dispatch() {
        let mut ctx = slot_context();
        ctx.resource = OperationResource::Sandbox;
        ctx.lease.op_kind = MajorOpKind::PauseSandbox;
        ctx.quiescence_target = QuiescenceTarget::RetainedRuntime {
            runtime_id: "retained-runtime".into(),
            boot_id: "original-boot".into(),
            home_identity: "original-home".into(),
        };
        for (boot, home, closed, ready, accepted) in [
            ("original-boot", "original-home", true, true, true),
            ("successor-boot", "original-home", true, true, false),
            ("original-boot", "different-home", true, true, false),
            ("original-boot", "original-home", false, true, false),
            ("original-boot", "original-home", true, false, false),
        ] {
            let evidence = QuiescenceEvidence::RetainedRuntime {
                authority: QuiescenceAuthority {
                    action_key: ctx.quiescence_key().to_string(),
                    runtime_generation: ctx.runtime_generation,
                    owner_member: ctx.lease.owner_member.clone(),
                    owner_epoch: ctx.owner_epoch,
                },
                runtime_id: "retained-runtime".into(),
                boot_id: boot.into(),
                home_identity: home.into(),
                suspend_dispatch_closed: closed,
                original_runtime_ready: ready,
            };
            assert_eq!(QuiescenceProof::confirm(&ctx, evidence).is_some(), accepted);
        }
    }

    struct ConfirmedRollback;

    #[async_trait::async_trait]
    impl TimeoutPersistence for ConfirmedRollback {
        async fn mark_fencing_rollback(
            &self,
            _: &OperationContext,
            cause: Option<RollbackCause>,
        ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
            assert_eq!(cause, None);
            Ok(Confirmed::Replayed(RollbackCause::Deadline))
        }

        async fn schedule_retry(
            &self,
            _: &OperationContext,
            _: i64,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            panic!("a fencing rollback cannot retry Phase B")
        }
    }

    fn slot_context() -> OperationContext {
        let mut lease = ActiveOpLease::successor(
            None,
            "stop-original".into(),
            MajorOpKind::StopAgent,
            "member-a".into(),
            0,
        )
        .unwrap();
        lease.phase = OpExecPhase::FencingRollback;
        OperationContext {
            sandbox_id: SandboxId("sbx-proof-fixture".into()),
            resource: OperationResource::Agent("agt-proof-fixture".into()),
            lease,
            owner_epoch: 2,
            runtime_generation: 9,
            attempt: 0,
            quiescence_target: QuiescenceTarget::AgentSlot {
                runtime_id: "runtime-retained".into(),
                boot_id: "boot-a".into(),
                slot: "slot-one".into(),
                authority_fence: 10,
            },
        }
    }

    fn slot_evidence(ctx: &OperationContext) -> QuiescenceEvidence {
        QuiescenceEvidence::AgentSlot {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().as_str().into(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            runtime_id: "runtime-retained".into(),
            boot_id: "boot-a".into(),
            slot: "slot-one".into(),
            authority_fence: 11,
            surviving_processes: 0,
        }
    }

    #[tokio::test]
    async fn old_zero_process_receipt_keeps_successor_rollback_pending() {
        let original = slot_context();
        let mut new_operation = original.clone();
        new_operation.lease = ActiveOpLease::successor(
            Some(&original.lease),
            "stop-successor".into(),
            MajorOpKind::StopAgent,
            original.lease.owner_member.clone(),
            100,
        )
        .unwrap();
        new_operation.lease.phase = OpExecPhase::FencingRollback;
        let mut new_generation = original.clone();
        new_generation.runtime_generation += 1;
        let mut new_boot = original.clone();
        if let QuiescenceTarget::AgentSlot { boot_id, .. } = &mut new_boot.quiescence_target {
            *boot_id = "boot-b".into();
        }
        let mut new_epoch = original.clone();
        new_epoch.owner_epoch += 1;
        let mut new_member = original.clone();
        new_member.lease = original.lease.take_over("member-b".into(), 5_001).unwrap();
        assert_ne!(new_member.lease.op_fence, original.lease.op_fence);
        assert_eq!(new_member.quiescence_key(), original.quiescence_key());
        let guard = FencedTimeoutGuard::new(&ConfirmedRollback, &|| 1);

        for successor in [
            new_operation,
            new_generation,
            new_boot,
            new_epoch,
            new_member,
        ] {
            let observation = slot_evidence(&original);
            let result = guard
                .run(
                    &successor,
                    async { panic!("Phase B cannot run after R1") },
                    async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                    async |()| panic!("Phase C cannot run after R1"),
                    async |_, _| panic!("R3 cannot consume the superseded observation"),
                )
                .await
                .unwrap();
            assert_eq!(result, Outcome::AwaitingQuiescence);
        }

        let observation = slot_evidence(&original);
        let result = guard
            .run(
                &original,
                async { panic!("Phase B cannot run after R1") },
                async |ctx| Ok(QuiescenceProof::confirm(ctx, observation)),
                async |()| panic!("Phase C cannot run after R1"),
                async |proof, cause| {
                    assert_eq!(cause, RollbackCause::Deadline);
                    assert!(matches!(
                        proof.observation(),
                        QuiescenceEvidence::AgentSlot {
                            authority_fence: 11,
                            surviving_processes: 0,
                            ..
                        }
                    ));
                    Ok(Confirmed::Applied(()))
                },
            )
            .await
            .unwrap();
        assert_eq!(result, Outcome::RolledBack);
    }
}
