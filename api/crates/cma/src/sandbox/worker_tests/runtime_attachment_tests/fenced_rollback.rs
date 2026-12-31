use super::{Arc, SystemTime};
use crate::agent_manager::shard_router::{DispatchRouting, ShardRouter};
use crate::agent_manager::takeover::{ConfirmedSandboxReceiver, SandboxOperationAuthority};
use crate::sandbox::worker::execution::{CreatePath, SandboxOperationEffects};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof, RollbackCause,
};
use crate::sandbox::worker::{with_confirmed_sandbox_receiver, SandboxReceiverCustody};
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
    check_receiver_scope: bool,
}

impl TimedOutRevive {
    fn new(fixture: &Fixture, provider: ProviderState) -> Self {
        Self {
            store: fixture.store.clone(),
            action: fixture.ctx.quiescence_key(),
            provider,
            check_receiver_scope: false,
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
        if self.check_receiver_scope {
            let SandboxOperationAuthority::Receiver(receiver) = fixture_receiver(ctx) else {
                unreachable!("fixture builds a receiver acknowledgement");
            };
            let identity = &receiver.acknowledgement.owner.runtime;
            let mut wrong_boot = identity.clone();
            wrong_boot.boot_id.push_str("-other");
            let refused: Option<()> =
                with_confirmed_sandbox_receiver(ctx, &receiver.handle, &wrong_boot, async {
                    panic!("an acknowledgement for a different boot must never poll I/O");
                })
                .await?;
            assert_eq!(refused, None);
            assert_eq!(
                with_confirmed_sandbox_receiver(ctx, &receiver.handle, identity, async {}).await?,
                Some(())
            );
        }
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

fn fixture_receiver(claim: &OperationContext) -> SandboxOperationAuthority {
    use layer3_adapter::owner_protocol::{
        SandboxOwnerAcknowledgement, SandboxTransportOwner, OWNER_PROTOCOL_VERSION,
    };
    use layer3_adapter::{wire::v4::RuntimeIdentity, RuntimeHandle};

    SandboxOperationAuthority::Receiver(ConfirmedSandboxReceiver {
        handle: RuntimeHandle::new("fixture-revive-handle"),
        acknowledgement: SandboxOwnerAcknowledgement {
            owner: SandboxTransportOwner {
                protocol: OWNER_PROTOCOL_VERSION,
                runtime: RuntimeIdentity {
                    sandbox_id: claim.sandbox_id.to_string(),
                    generation: claim.runtime_generation,
                    home_identity: "a".repeat(43),
                    boot_id: "fixture-boot".into(),
                },
                instance_id: claim.lease.owner_member.clone(),
                epoch: claim.owner_epoch,
            },
        },
        valid_until: Instant::now() + Duration::from_secs(4),
        lease: layer3_adapter::owner_protocol::SandboxReceiverLease::Standard,
    })
}

struct ConfirmedFixtureReceiver(MongoSandboxStore);

#[async_trait::async_trait]
impl SandboxReceiverCustody for ConfirmedFixtureReceiver {
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        incumbent: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, incumbent.lease.owner_member);
        assert_eq!(incumbent.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(read_operation(&self.0, incumbent).await, *incumbent);
        Ok(Some(fixture_receiver(incumbent)))
    }
}

async fn read_operation(store: &MongoSandboxStore, ctx: &OperationContext) -> OperationContext {
    store
        .read_admitted_sandbox_operation(&ctx.sandbox_id, sandbox_shard_id(ctx.resource_id()))
        .await
        .unwrap()
        .unwrap()
}

pub(super) async fn reopen(fixture: &Fixture) -> Fixture {
    let uri = std::env::var("CHRONO_TEST_MONGODB_URI").expect("disposable replica set is required");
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

pub(in crate::sandbox::worker_tests) fn routing(
    fixture: &Fixture,
    member: &str,
) -> (Arc<ShardRouter>, DispatchRouting) {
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
            ConfirmedFixtureReceiver(fixture.store.clone()),
            TimedOutRevive {
                check_receiver_scope: true,
                ..TimedOutRevive::new(fixture, provider)
            },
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
    let (_, routing) = routing(&independent, &admitted.ctx.lease.owner_member);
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
    async fn confirm_operation(
        &self,
        scope: &WorkScope<'_>,
        claim: &OperationContext,
    ) -> Result<Option<SandboxOperationAuthority>, SandboxStoreError> {
        assert_eq!(scope.member_instance_id, claim.lease.owner_member);
        assert_eq!(claim.lease.phase, OpExecPhase::FencingRollback);
        assert_eq!(read_operation(&self.store, claim).await, *claim);
        self.entered.notify_one();
        self.release.notified().await;
        Ok(Some(fixture_receiver(claim)))
    }
}

pub(in crate::sandbox::worker_tests) async fn assert_takeover_precedes_receiver_confirmation(
    fixture: &Fixture,
) {
    let member = "fixture-successor";
    let (router, routing) = routing(fixture, member);
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let worker = fixture.worker_for(member).await;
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
    let (result, successor) = tokio::join!(worker.run_due_in(SystemTime::now(), &routing), async {
        tokio::time::timeout(Duration::from_secs(10), entered.notified())
            .await
            .unwrap();
        let successor = read_operation(&fixture.store, &fixture.ctx).await;
        assert_eq!(successor.lease.op_fence, fixture.ctx.lease.op_fence + 1);
        assert_eq!(successor.lease.owner_member, member);
        assert_eq!(successor.owner_epoch, fixture.ctx.owner_epoch + 1);
        assert_eq!(successor.lease.op_id, fixture.ctx.lease.op_id);
        assert_eq!(
            successor.lease.deadline_at_ms,
            fixture.ctx.lease.deadline_at_ms
        );
        assert_eq!(successor.keys(), fixture.ctx.keys());
        router.drain();
        release.notify_one();
        successor
    });
    assert_eq!(result.unwrap(), 0);
    // Draining releases only the lease. The next owner inherits the same
    // rollback, effect keys and admission deadline without waiting for expiry.
    let released = read_operation(&fixture.store, &fixture.ctx).await;
    let phases = fixture.store.sandbox_phases("reviving");
    assert!(released.lease.lease_until_ms < successor.lease.lease_until_ms);
    assert!(released.lease.lease_until_ms <= phases.server_time_ms().await.unwrap());
    let mut expected = successor.clone();
    expected.lease.lease_until_ms = released.lease.lease_until_ms;
    assert_eq!(released, expected);
    assert_eq!(
        worker
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    assert_eq!(fixture.read_lease().await, released.lease);
    let Confirmed::Applied(next) = phases
        .claim_expired_operation(&released, "fixture-next", released.owner_epoch + 1)
        .await
        .unwrap()
    else {
        panic!("a displaced rollback must be reclaimable");
    };
    assert_eq!(next.lease.op_fence, released.lease.op_fence + 1);
    assert_eq!(next.lease.phase, OpExecPhase::FencingRollback);
    assert_eq!(next.lease.deadline_at_ms, successor.lease.deadline_at_ms);
    assert_eq!(next.keys(), successor.keys());
    assert_eq!(
        phases.confirm_claim(&successor).await.unwrap(),
        Confirmed::StaleFence
    );
}
