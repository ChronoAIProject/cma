use crate::sandbox::worker::fenced_timeout::{
    Confirmed, FencedTimeoutGuard, OperationContext, OperationResource, Outcome,
    ProviderObjectVersion, QuiescenceAuthority, QuiescenceEvidence, QuiescenceProof,
    QuiescenceTarget,
};
use crate::store::MongoSandboxStore;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use layer2_core::{sandbox_shard_id, SandboxId};
use mongodb::bson::{self, doc, Document};
use mongodb::{options::ClientOptions, Client, Collection};

pub(in crate::sandbox) struct Fixture {
    pub(in crate::sandbox) client: Client,
    pub(in crate::sandbox) store: MongoSandboxStore,
    pub(in crate::sandbox) rows: Collection<Document>,
    pub(in crate::sandbox) ctx: OperationContext,
    pub(in crate::sandbox) now_ms: i64,
}

pub(in crate::sandbox) enum LeaseTiming {
    ActiveBudget,
    ElapsedBudget,
    ExpiredLease,
}

impl Fixture {
    pub(in crate::sandbox) async fn open(uri: &str, timing: LeaseTiming) -> Self {
        let uri = std::env::var(uri).expect("disposable replica set is required");
        let name = format!("cma_b1_{}", uuid::Uuid::new_v4().simple());
        let mut options = ClientOptions::parse(&uri).await.unwrap();
        options.app_name = Some(name.clone());
        let client = Client::with_options(options).unwrap();
        let store = MongoSandboxStore::open(&client, &name).await.unwrap();
        let now_ms = store
            .sandbox_phases("reviving")
            .server_time_ms()
            .await
            .unwrap();
        let admitted_ms = match timing {
            LeaseTiming::ActiveBudget => now_ms,
            LeaseTiming::ElapsedBudget | LeaseTiming::ExpiredLease => now_ms - 91_000,
        };
        let mut lease = ActiveOpLease::successor(
            None,
            "revive-fixture".into(),
            MajorOpKind::ReviveSandbox,
            "fixture-owner-a".into(),
            admitted_ms,
        )
        .unwrap();
        if matches!(timing, LeaseTiming::ElapsedBudget) {
            lease = lease.reacquire_expired(now_ms).unwrap();
        }
        let ctx = OperationContext {
            sandbox_id: SandboxId("sbx-expired-revive".into()),
            resource: OperationResource::Sandbox,
            lease,
            owner_epoch: 1,
            runtime_generation: 5,
            attempt: 0,
            quiescence_target: QuiescenceTarget::Allocation {
                allocation_id: "fixture-allocation".into(),
                claim: Some(ProviderObjectVersion {
                    uid: "fixture-claim".into(),
                    resource_version: "10".into(),
                }),
                controller: Some(ProviderObjectVersion {
                    uid: "fixture-controller".into(),
                    resource_version: "11".into(),
                }),
            },
        };
        let rows = client.database(&name).collection("sandboxes");
        rows.insert_one(doc! {
            "_id": ctx.sandbox_id.as_str(),
            "status": "reviving",
            "owner_epoch": 1_i64,
            "runtime_generation": 5_i64,
            "op_quiescence_target": bson::serialize_to_document(&ctx.quiescence_target).unwrap(),
            "op_attempt": i64::from(ctx.attempt),
            "shard_id": i32::from(sandbox_shard_id(ctx.resource_id())),
            "op_lease": bson::serialize_to_document(&ctx.lease).unwrap(),
        })
        .await
        .unwrap();
        Self {
            client,
            store,
            rows,
            ctx,
            now_ms,
        }
    }

    pub(in crate::sandbox) async fn read_lease(&self) -> ActiveOpLease {
        let row = self
            .rows
            .find_one(doc! { "_id": self.ctx.sandbox_id.as_str() })
            .await
            .unwrap()
            .unwrap();
        bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone()).unwrap()
    }

    pub(in crate::sandbox) async fn take_over(&self, member: &str, epoch: u64) -> OperationContext {
        let incumbent = self
            .store
            .read_admitted_sandbox_operation(
                &self.ctx.sandbox_id,
                sandbox_shard_id(self.ctx.resource_id()),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(incumbent, self.ctx);
        let successor = self
            .store
            .sandbox_phases("reviving")
            .claim_expired_operation(&incumbent, member, epoch)
            .await
            .unwrap();
        let Confirmed::Applied(successor) = successor else {
            panic!("expired lease was not transferred: {successor:?}");
        };
        assert_eq!(self.read_lease().await, successor.lease);
        successor
    }

    pub(in crate::sandbox) async fn worker(&self) -> std::sync::Arc<super::SandboxWorker> {
        self.worker_for(&self.ctx.lease.owner_member).await
    }

    pub(in crate::sandbox) async fn worker_for(
        &self,
        member: &str,
    ) -> std::sync::Arc<super::SandboxWorker> {
        use super::{Arc, Duration, Harness, SandboxWorker, SandboxWorkerConfig};

        let fixture = Harness::new(Vec::new(), 0, Duration::ZERO).await;
        let config = SandboxWorkerConfig::new(
            member,
            "fixture",
            super::runtime_image(),
            fixture.policy.clone(),
        );
        let dependencies = fixture.worker_dependencies(
            Arc::new(self.store.clone()),
            Arc::clone(&fixture.adapter),
            fixture.credentials.clone(),
        );
        SandboxWorker::new(dependencies, config)
    }

    pub(in crate::sandbox) async fn drop_database(self) {
        self.client
            .database(&self.rows.namespace().db)
            .drop()
            .await
            .unwrap();
    }
}

pub(in crate::sandbox) fn allocation_proof(
    ctx: &OperationContext,
    surviving_pods: usize,
) -> Option<QuiescenceProof> {
    QuiescenceProof::confirm(
        ctx,
        QuiescenceEvidence::Allocation {
            authority: QuiescenceAuthority {
                action_key: ctx.quiescence_key().as_str().into(),
                runtime_generation: ctx.runtime_generation,
                owner_member: ctx.lease.owner_member.clone(),
                owner_epoch: ctx.owner_epoch,
            },
            target: ctx.quiescence_target.clone(),
            late_requests_fenced: true,
            inventory_complete: true,
            surviving_pods,
        },
    )
}

pub(in crate::sandbox) async fn assert_late_allocation_refused(fixture: &Fixture) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::oneshot;

    let fenced = AtomicBool::new(false);
    let (release, wait) = oneshot::channel();
    let (refused, reply) = oneshot::channel();
    let old_request = async {
        wait.await.unwrap();
        refused.send(fenced.load(Ordering::SeqCst)).unwrap();
    };
    let phases = fixture.store.sandbox_phases("reviving");
    let now = || fixture.now_ms;
    let guard = FencedTimeoutGuard::new(&phases, &now);
    let mut rollback = fixture.ctx.clone();
    rollback.lease.phase = OpExecPhase::FencingRollback;
    let drive = guard.run(
        &fixture.ctx,
        async { panic!("expired admission must not execute again") },
        async |ctx| {
            assert_eq!(
                fixture.read_lease().await.phase,
                OpExecPhase::FencingRollback
            );
            fenced.store(true, Ordering::SeqCst);
            release.send(()).unwrap();
            assert!(reply.await.unwrap());
            Ok(allocation_proof(ctx, 0))
        },
        async |()| panic!("expired allocation cannot publish success"),
        async |proof, cause| {
            phases
                .commit_rollback_phase(
                    &rollback,
                    proof,
                    cause,
                    doc! { "$set": { "status": "paused" } },
                )
                .await
        },
    );
    let (result, ()) = tokio::join!(drive, old_request);
    assert_eq!(result.unwrap(), Outcome::RolledBack);
    let row = fixture
        .rows
        .find_one(doc! { "_id": fixture.ctx.resource_id() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "paused");
}
