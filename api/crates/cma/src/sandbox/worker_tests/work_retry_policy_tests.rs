use super::super::*;

use crate::sandbox::worker::execution::{CreatePath, SandboxOperationEffects};
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, ExecError, OperationContext, Outcome, PhaseBError, QuiescenceProof, RollbackCause,
    TimeoutPersistence,
};
use crate::store::MongoSandboxStore;
use layer2_core::operation_keys::DerivedOpKey;

#[path = "work_retry_policy_tests/authority.rs"]
mod authority;

pub(in crate::sandbox::worker_tests) async fn assert_standalone_retry_after_lease_expiry() {
    use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};
    use mongodb::bson::doc;

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    let admitted = &fixture.ctx;
    let phases = fixture.store.sandbox_phases("reviving");
    let due_at_ms = admitted.lease.lease_until_ms + 100;
    let shard = layer2_core::sandbox_shard_id(admitted.resource_id());
    authority::assert_retry_requires_exact_authority(&fixture, due_at_ms).await;
    assert_eq!(
        phases
            .mark_fencing_rollback(admitted, Some(RollbackCause::Deadline))
            .await
            .unwrap(),
        Confirmed::Superseded
    );
    assert_eq!(
        phases.schedule_retry(admitted, due_at_ms).await.unwrap(),
        Confirmed::Applied(())
    );
    assert!(fixture
        .store
        .read_admitted_sandbox_operation(&admitted.sandbox_id, shard)
        .await
        .unwrap()
        .is_none());
    let now_ms = phases.server_time_ms().await.unwrap();
    let remaining_ms = u64::try_from(due_at_ms.saturating_sub(now_ms).max(0)).unwrap();
    tokio::time::sleep(Duration::from_millis(remaining_ms + 20)).await;

    let expired = fixture
        .store
        .read_admitted_sandbox_operation(&admitted.sandbox_id, shard)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(expired.attempt, 1);
    assert_eq!(expired.lease, admitted.lease);
    let Confirmed::Applied(resumed) = phases
        .claim_expired_operation(&expired, &admitted.lease.owner_member, admitted.owner_epoch)
        .await
        .unwrap()
    else {
        panic!("the standalone member did not recover its due operation");
    };
    assert_eq!(resumed.lease.op_fence, expired.lease.op_fence + 1);
    assert_eq!(resumed.lease.op_id, admitted.lease.op_id);
    assert_eq!(resumed.owner_epoch, admitted.owner_epoch);
    assert_eq!(resumed.lease.deadline_at_ms, admitted.lease.deadline_at_ms);
    assert_eq!(resumed.keys(), admitted.keys());
    let selector = doc! { "_id": admitted.resource_id() };
    let after_reacquisition = fixture.rows.find_one(selector.clone()).await.unwrap();
    assert_eq!(
        phases
            .schedule_retry(&expired, due_at_ms + 1_000)
            .await
            .unwrap(),
        Confirmed::StaleFence
    );
    assert_eq!(
        fixture.rows.find_one(selector).await.unwrap(),
        after_reacquisition
    );
    let worker = fixture.worker().await;
    let effects = RetryRevive {
        store: &fixture.store,
        action: admitted.keys().supervisor_operation_key("revive"),
        attempt: 1,
        paused: None,
    };
    assert_eq!(
        worker
            .execute_admitted(&fixture.store, &expired, &effects)
            .await
            .unwrap(),
        Outcome::StaleFence
    );
    assert_eq!(
        worker
            .execute_admitted(&fixture.store, &resumed, &effects)
            .await
            .unwrap(),
        Outcome::Published
    );
    let row = fixture
        .rows
        .find_one(doc! { "_id": admitted.resource_id() })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.get_str("status").unwrap(), "active");
    assert_eq!(row.get_str("op_committed_phase").unwrap(), "executing");
    fixture.drop_database().await;
}

struct RetryRevive<'a> {
    store: &'a MongoSandboxStore,
    action: DerivedOpKey,
    attempt: u32,
    paused: Option<(&'a tokio::sync::Notify, &'a tokio::sync::Notify)>,
}

pub(in crate::sandbox::worker_tests) async fn assert_live_revival_renews_during_the_effect() {
    use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    let worker = fixture.worker().await;
    let entered = tokio::sync::Notify::new();
    let release = tokio::sync::Notify::new();
    let effects = RetryRevive {
        store: &fixture.store,
        action: fixture.ctx.keys().supervisor_operation_key("revive"),
        attempt: 0,
        paused: Some((&entered, &release)),
    };
    let renewal = async {
        entered.notified().await;
        let renewed = tokio::time::timeout(Duration::from_secs(4), async {
            loop {
                let lease = fixture.read_lease().await;
                if lease.lease_until_ms > fixture.ctx.lease.lease_until_ms {
                    break lease;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(renewed.op_fence, fixture.ctx.lease.op_fence);
        assert_eq!(renewed.deadline_at_ms, fixture.ctx.lease.deadline_at_ms);
        assert_eq!(
            renewed.effect_keys(fixture.ctx.resource_id()),
            fixture.ctx.keys()
        );
        release.notify_one();
    };
    let (result, ()) = tokio::join!(
        worker.execute_admitted(&fixture.store, &fixture.ctx, &effects),
        renewal
    );
    assert_eq!(result.unwrap(), Outcome::Published);
    fixture.drop_database().await;
}

pub(in crate::sandbox::worker_tests) async fn assert_sealed_retirement_retries() {
    use crate::agent_manager::shard_router::DispatchRouting;
    use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
    use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming};
    use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
    use layer2_core::sandbox::store::SandboxStore as _;
    use layer2_core::OutboxStatus;
    use mongodb::bson::{self, doc, Document};

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", LeaseTiming::ActiveBudget).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let parent = harness.create().await;
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    let database = fixture.client.database(&fixture.rows.namespace().db);
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": parent.id.as_str(), "document_schema_version": 1_i64,
            "record": bson::serialize_to_document(&crate::sandbox::CredentialIssuance {
                operation_id: "a".repeat(64),
                sandbox_id: parent.id.clone(), owner: parent.owner.clone(),
                generation: 1,
                identity: crate::sandbox::IssuanceIdentity::Prepared {
                    provider_identity: "b".repeat(64), request_digest: "c".repeat(64),
                },
                owner_authority: None,
                original_holder: "original-issuer".into(), original_fence: 1,
                created_at: parent.created_at.clone(), next_check_at: parent.created_at.clone(),
                state: crate::sandbox::IssuanceState::Unknown,
            }).unwrap(),
        })
        .await
        .unwrap();
    let phases = fixture.store.sandbox_phases("retiring");
    let now_ms = phases.server_time_ms().await.unwrap();
    assert!(matches!(
        fixture
            .store
            .seal_retirement(&RetireRequest {
                sandbox_id: &parent.id,
                owner: &parent.owner,
                op_id: "retriable-retirement",
                member: "original-member",
                now_ms,
            })
            .await
            .unwrap(),
        RetirementOutcome::Sealed(_)
    ));
    let store = Arc::new(fixture.store.clone());
    let writer = store.outbox_debts();
    let shard = [layer2_core::sandbox_shard_id(parent.id.as_str())];
    let mut due = writer.due_in(&shard, now_ms, 1).await.unwrap();
    let initial = due.pop().unwrap();
    assert_eq!(initial.attempts, 0);
    let ClaimOutcome::Claimed(first) = writer
        .claim_in(&initial, "first-worker", now_ms, now_ms + 5_000)
        .await
        .unwrap()
    else {
        panic!("the first worker must hold the pending credential debt");
    };
    let retry_at = now_ms + 100;
    assert_eq!(
        writer
            .finish_claim(
                &first,
                AttemptResult::Retry {
                    next_attempt_at_ms: retry_at,
                    error: AttemptError::Unavailable,
                },
                now_ms
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    assert!(writer
        .due_in(&shard, retry_at - 1, 1)
        .await
        .unwrap()
        .is_empty());

    let routing = DispatchRouting::fixture();
    let successor = fixture.worker().await;
    successor.install_sealed_retirements(store.clone()).unwrap();
    assert_eq!(
        successor
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        0
    );
    let waiting = store.get_sandbox(&parent.id).await.unwrap().unwrap();
    assert_eq!(waiting.status, SandboxStatus::Retiring);
    assert_eq!(waiting.runtime, parent.runtime);
    let remaining = retry_at.saturating_sub(phases.server_time_ms().await.unwrap());
    if remaining > 0 {
        tokio::time::sleep(Duration::from_millis(remaining as u64 + 10)).await;
    }
    let now_ms = phases.server_time_ms().await.unwrap();
    let writer = store.outbox_debts();
    let retry = writer
        .due_in(&shard, now_ms, 1)
        .await
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(retry.debt_key, initial.debt_key);
    assert_eq!(retry.attempts, 1);
    let ClaimOutcome::Claimed(current) = writer
        .claim_in(&retry, "replacement-worker", now_ms, now_ms + 5_000)
        .await
        .unwrap()
    else {
        panic!("the successor must acquire the same debt");
    };
    let receipt = AttemptResult::Settled {
        evidence_id: "fixture-provider-settlement".into(),
    };
    assert_eq!(
        writer
            .finish_claim(&first, receipt.clone(), now_ms)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(
        writer
            .finish_claim(&current, receipt, now_ms)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(
        successor
            .run_due_in(SystemTime::now(), &routing)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store.get_sandbox(&parent.id).await.unwrap().unwrap().status,
        SandboxStatus::Retired
    );
    fixture.drop_database().await;
}

#[async_trait::async_trait]
impl SandboxOperationEffects for RetryRevive<'_> {
    type Receipt = DerivedOpKey;
    type RollbackReceipt = ();

    async fn create(
        &self,
        _: &OperationContext,
        _: CreatePath,
    ) -> Result<Self::Receipt, PhaseBError> {
        panic!("unexpected creation");
    }
    async fn pause(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        panic!("unexpected pause");
    }
    async fn revive(&self, ctx: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        assert_eq!(ctx.attempt, self.attempt);
        let action = ctx.keys().supervisor_operation_key("revive");
        assert_eq!(action, self.action);
        if let Some((entered, release)) = self.paused {
            entered.notify_one();
            release.notified().await;
        }
        Ok(action)
    }
    async fn update_image(&self, _: &OperationContext) -> Result<Self::Receipt, PhaseBError> {
        panic!("unexpected image update");
    }
    async fn resume_retirement(
        &self,
        _: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("unexpected retirement");
    }
    async fn fence_and_confirm(
        &self,
        _: &OperationContext,
    ) -> Result<Option<(QuiescenceProof, Self::RollbackReceipt)>, ExecError> {
        panic!("retry remains inside the original hard deadline");
    }
    async fn commit_phase_c(
        &self,
        ctx: &OperationContext,
        receipt: Self::Receipt,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        assert_eq!(receipt, self.action);
        self.store
            .sandbox_phases("reviving")
            .commit_success_phase(ctx, mongodb::bson::doc! { "$set": { "status": "active" } })
            .await
    }
    async fn commit_phase_r(
        &self,
        _: &OperationContext,
        _: QuiescenceProof,
        _: Self::RollbackReceipt,
        _: RollbackCause,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        panic!("unexpected rollback");
    }
}

#[test]
fn sandbox_takeover_continues_the_budget_and_fences_the_old_holder() {
    use layer2_core::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};

    let admitted = ActiveOpLease::successor(
        None,
        "retry-sandbox-revive".into(),
        MajorOpKind::ReviveSandbox,
        "old-holder".into(),
        1_000,
    )
    .unwrap();
    let now = admitted.lease_until_ms;
    assert!(admitted.renew(now).is_none());
    let successor = admitted.take_over("successor".into(), now).unwrap();

    assert_eq!(successor.op_id, admitted.op_id);
    assert_eq!(successor.op_fence, admitted.op_fence + 1);
    assert_eq!(successor.owner_member, "successor");
    assert_eq!(successor.phase, OpExecPhase::Executing);
    assert_eq!(successor.deadline_at_ms, admitted.deadline_at_ms);
    assert_eq!(
        successor.effect_keys("fixture-sandbox"),
        admitted.effect_keys("fixture-sandbox"),
    );
    assert!(successor.renew(now + 1).is_some());
}

pub(in crate::sandbox::worker_tests) async fn assert_recovery_receipt_refuses_stale_fence_and_superseded_phase(
) {
    use crate::sandbox::worker_tests::harness::fenced_mongo::{Fixture, LeaseTiming::ActiveBudget};
    use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
    use layer2_core::sandbox::store::{
        SandboxLifecycleAgentScope, SandboxLifecycleMutation, SandboxMutationGuard,
        SandboxStore as _,
    };
    use layer2_core::sandbox::{SandboxEventKind, SandboxUnpublishedRecoveryQuiescence};
    use mongodb::bson::doc;

    let fixture = Fixture::open("CHRONO_TEST_MONGODB_URI", ActiveBudget).await;
    let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
    let parent = harness.create().await;
    fixture.store.create_sandbox(parent.clone()).await.unwrap();
    let mut ctx = fixture.ctx.clone();
    ctx.sandbox_id = parent.id.clone();
    ctx.lease.op_kind = MajorOpKind::UpdateSandboxImage;
    let at = layer2_core::now_rfc3339();
    let mutation = SandboxLifecycleMutation {
        guard: SandboxMutationGuard::capture(&parent),
        sandbox: parent.clone(),
        agents: vec![],
        agent_scope: SandboxLifecycleAgentScope::Touched,
        appended_at: at.clone(),
        events: vec![SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(SandboxUnpublishedRecoveryQuiescence {
                operation_id: ctx.lease.op_id.clone(),
                runtime_id: "fixture-runtime".into(),
                runtime_generation: ctx.runtime_generation,
                home_identity: "fixture-home".into(),
                boot_id: None,
                provider_plan_sha256: "a".repeat(64),
                runtime_process_absent: true,
                conversations: vec![],
                completed_at: at,
            }),
        }],
    };
    let selector = doc! { "_id": parent.id.as_str() };
    let events = fixture
        .store
        .sandbox_events(&parent.id, 0, 10)
        .await
        .unwrap();
    for (fence_delta, phase, expected) in [
        (1, OpExecPhase::Executing, Confirmed::StaleFence),
        (0, OpExecPhase::FencingRollback, Confirmed::Superseded),
    ] {
        let mut settled = ctx.lease.clone();
        settled.op_fence += fence_delta;
        settled.phase = phase;
        fixture
            .rows
            .update_one(
                selector.clone(),
                doc! { "$set": {
                    "status": "rotating",
                    "op_lease": mongodb::bson::serialize_to_document(&settled).unwrap(),
                } },
            )
            .await
            .unwrap();
        let baseline = fixture.rows.find_one(selector.clone()).await.unwrap();
        assert_eq!(
            crate::store::lifecycle_transaction::commit_lifecycle_classified(
                &fixture.store,
                mutation.clone(),
                None,
                Some(&ctx),
            )
            .await
            .unwrap(),
            expected,
        );
        assert_eq!(
            fixture.rows.find_one(selector.clone()).await.unwrap(),
            baseline
        );
        assert_eq!(
            fixture
                .store
                .sandbox_events(&parent.id, 0, 10)
                .await
                .unwrap(),
            events
        );
    }
    fixture.drop_database().await;
}
