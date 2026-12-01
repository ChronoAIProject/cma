use super::*;

#[path = "retirement_reauthorization_disable_tests.rs"]
mod retirement_reauthorization_disable_tests;
#[path = "retirement_reauthorization_replacement_tests.rs"]
mod retirement_reauthorization_replacement_tests;

use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome, RetirementPublication};
use crate::store::outbox_debts::{AttemptError, AttemptResult, ClaimOutcome, WriteDisposition};
use layer2_core::OutboxStatus;
use mongodb::bson::{doc, DateTime, Document};

fn clock() -> i64 {
    DateTime::now().timestamp_millis()
}

async fn retry(fixture: &CredentialRetirementFixture, error: AttemptError) -> i64 {
    let now_ms = clock();
    let claim = fixture.claim(now_ms).await;
    let due_at = now_ms + 1_000;
    assert_eq!(
        fixture
            .store
            .outbox_debts()
            .finish_claim(
                &claim,
                AttemptResult::Retry {
                    next_attempt_at_ms: due_at,
                    error
                },
                now_ms,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    assert!(fixture.due(now_ms).await.is_empty());
    fixture.assert_pending().await;
    due_at
}

async fn wait_until_due(due_at: i64) {
    let remaining = u64::try_from(due_at.saturating_sub(clock()).max(0)).unwrap();
    tokio::time::sleep(Duration::from_millis(remaining + 10)).await;
}

fn assert_same_debt(original: &Document, current: &Document) {
    for field in ["_id", "owner_id", "op_fence", "payload"] {
        assert_eq!(original.get(field), current.get(field), "{field}");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unavailable_or_untrusted_retirement_census_retains_authority_and_paces_retry() {
    for error in [
        AttemptError::Unavailable,
        AttemptError::ProofUnavailable,
        AttemptError::ReauthorizationRequired,
    ] {
        let fixture = CredentialRetirementFixture::open().await;
        let original = fixture.debt().await;
        let due_at = retry(&fixture, error).await;
        let pending = fixture.debt().await;
        assert_eq!(pending.get_i64("next_attempt_at_ms").unwrap(), due_at);
        assert_eq!(pending.get_i64("attempts").unwrap(), 1);
        assert!(pending.get("settlement").is_none());
        assert_same_debt(&original, &pending);
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn permanent_revocation_outage_finishes_retry_budget_and_retains_custody() {
    let fixture = CredentialRetirementFixture::open().await;
    let original = fixture.debt().await;
    let rows = fixture.database.collection::<Document>("outbox_debts");
    let updated = rows
        .update_one(
            doc! { "_id": original.get_str("_id").unwrap() },
            doc! { "$set": { "attempts": i64::MAX - 1 } },
        )
        .await
        .unwrap();
    assert_eq!(updated.modified_count, 1);
    let now_ms = clock();
    let claim = fixture.claim(now_ms).await;
    assert_eq!(
        fixture
            .store
            .outbox_debts()
            .finish_claim(
                &claim,
                AttemptResult::Retry {
                    next_attempt_at_ms: now_ms + 1_000,
                    error: AttemptError::Unavailable
                },
                now_ms,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::DeadLetter)
    );
    let stopped = fixture.debt().await;
    assert_eq!(stopped.get_str("last_error").unwrap(), "counter_exhausted");
    assert_eq!(stopped.get_i64("attempts").unwrap(), i64::MAX);
    assert_same_debt(&original, &stopped);
    assert!(fixture.due(now_ms + 3_600_000).await.is_empty());
    fixture.assert_pending().await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unqualified_issuance_preserves_original_debt_and_released_slot() {
    let fixture = CredentialRetirementFixture::open().await;
    let original = fixture.debt().await;
    let now_ms = clock();
    let claim = fixture.claim(now_ms).await;
    assert_eq!(
        fixture
            .store
            .outbox_debts()
            .finish_claim(
                &claim,
                AttemptResult::DeadLetter {
                    error: AttemptError::AuthorityMismatch
                },
                now_ms,
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::DeadLetter)
    );
    let stopped = fixture.debt().await;
    assert_eq!(stopped.get_str("last_error").unwrap(), "authority_mismatch");
    assert_same_debt(&original, &stopped);
    fixture.assert_pending().await;
    let parent = fixture
        .database
        .collection::<Document>("sandboxes")
        .find_one(doc! { "_id": fixture.parent.id.as_str() })
        .await
        .unwrap()
        .unwrap();
    assert!(parent.get_bool("owner_slot_released").unwrap());
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_provider_authority_cannot_authorize_cleanup_from_empty_parent_metadata() {
    let fixture = CredentialRetirementFixture::open().await;
    assert!(fixture.parent.credential.current.is_none());
    assert!(fixture.parent.credential.pending.is_none());
    let debt = fixture.debt().await;
    assert!(debt.get_document("payload").is_ok());
    let _ = retry(&fixture, AttemptError::ProofUnavailable).await;
    assert_same_debt(&debt, &fixture.debt().await);
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn verified_reauthorization_requeues_parked_retirement_once_across_workers() {
    for lose_reply in [false, true] {
        let fixture = CredentialRetirementFixture::open().await;
        let original = fixture.debt().await;
        wait_until_due(retry(&fixture, AttemptError::ReauthorizationRequired).await).await;
        if lose_reply {
            let due_at = retry(&fixture, AttemptError::Unavailable).await;
            assert_same_debt(&original, &fixture.debt().await);
            wait_until_due(due_at).await;
        }
        let now_ms = clock();
        let due = fixture.due(now_ms).await;
        let [candidate] = due.as_slice() else {
            panic!("one original debt must be due");
        };
        let writer = fixture.store.outbox_debts();
        let (first, second) = tokio::join!(
            writer.claim_in(candidate, "fixture-first-manager", now_ms, now_ms + 5_000),
            writer.claim_in(candidate, "fixture-second-manager", now_ms, now_ms + 5_000),
        );
        let claim = match (first.unwrap(), second.unwrap()) {
            (ClaimOutcome::Claimed(claim), ClaimOutcome::Superseded)
            | (ClaimOutcome::Superseded, ClaimOutcome::Claimed(claim)) => claim,
            _ => panic!("only one worker may claim the original debt"),
        };
        let verified = AttemptResult::Settled {
            evidence_id: "fixture-reauthorized-issuer".into(),
        };
        assert_eq!(
            writer
                .finish_claim(&claim, verified.clone(), now_ms)
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
        assert_eq!(
            writer.finish_claim(&claim, verified, now_ms).await.unwrap(),
            WriteDisposition::Superseded
        );
        let settled = fixture.debt().await;
        assert_same_debt(&original, &settled);
        assert!(matches!(
            fixture
                .store
                .publish_retirement(&fixture.target(), now_ms, Duration::from_secs(30))
                .await
                .unwrap(),
            RetirementPublication::Retired { .. }
        ));
        fixture.database.drop().await.unwrap();
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn operator_can_resume_waiting_retirement_without_clearing_debt() {
    let fixture = CredentialRetirementFixture::open().await;
    let _ = retry(&fixture, AttemptError::ReauthorizationRequired).await;
    let pending = fixture.debt().await;
    let now_ms = clock();
    let request = RetireRequest {
        sandbox_id: &fixture.parent.id,
        owner: &fixture.parent.owner,
        op_id: &fixture.receipt.op_id,
        member: "fixture-replacement-manager",
        now_ms,
    };
    assert_eq!(
        fixture.store.seal_retirement(&request).await.unwrap(),
        RetirementOutcome::Replayed(fixture.receipt.clone())
    );
    let stale = crate::sandbox::native_retire::RetireTarget {
        write_fence: fixture.receipt.op_fence + 1,
        ..fixture.target()
    };
    assert_eq!(
        fixture
            .store
            .publish_retirement(&stale, now_ms, Duration::ZERO)
            .await
            .unwrap(),
        RetirementPublication::Superseded
    );
    assert_eq!(fixture.debt().await, pending);
    fixture.assert_pending().await;
    fixture.database.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_owner_credential_without_issuance_scope_stays_parked_for_operations() {
    let fixture = CredentialRetirementFixture::open().await;
    let original = fixture.debt().await;
    let due_at = retry(&fixture, AttemptError::ReauthorizationRequired).await;
    let pending = fixture.debt().await;
    assert_eq!(pending.get_i64("next_attempt_at_ms").unwrap(), due_at);
    assert!(pending.get("settlement").is_none());
    assert_same_debt(&original, &pending);
    fixture.database.drop().await.unwrap();
}

async fn park_for_owner_reauthorization(h: &Harness, issued_scope_known: bool) -> Sandbox {
    use layer2_core::sandbox::RetirementAuthorityVersion;
    let created = h.create().await;
    let now = start_time(&created);
    let active = h.drive_active(&created.id, now).await;
    *h.credentials.retirement_issued_authority.lock().unwrap() =
        issued_scope_known.then_some(RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [3; 32],
            granted_at_ms: 1,
            token_generation: None,
        });
    h.credentials
        .require_retirement_authority
        .store(true, Ordering::SeqCst);
    h.service
        .delete(&caller("owner", [Capability::DeleteOwnSandbox]), &active.id)
        .await
        .unwrap();
    h.run(&active.id, now).await;
    for _ in 0..=layer2_core::sandbox::work_retry::WORK_RETRY_EXTERNAL_BUDGET {
        let row = h.stored(&active.id).await;
        h.run(&active.id, stamp_time(&row.work.ready_at)).await;
    }
    h.stored(&active.id).await
}

pub(super) struct CredentialRetirementFixture {
    pub database: mongodb::Database,
    pub store: crate::store::MongoSandboxStore,
    pub parent: Sandbox,
    pub receipt: crate::sandbox::native_retire::RetirementReceipt,
}

impl CredentialRetirementFixture {
    pub async fn open() -> Self {
        use crate::sandbox::native_retire::{RetireRequest, RetirementOutcome};
        use crate::store::MongoSandboxStore;

        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let harness = Harness::new(Vec::new(), 0, Duration::from_secs(60)).await;
        let parent = harness.create().await;
        assert!(parent.credential.source.is_managed());
        store.create_sandbox(parent.clone()).await.unwrap();
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! {
                "_id": parent.id.as_str(),
                "record": {
                    "operation_id": "fixture-original-mint",
                    "sandbox_id": parent.id.as_str(),
                    "owner": parent.owner.as_str(),
                    "generation": 1_i64,
                    "identity": {
                        "kind": "prepared",
                        "provider_identity": "a".repeat(64),
                        "request_digest": "b".repeat(64),
                    },
                    "original_holder": "fixture-issuer",
                    "original_fence": 1_i64,
                    "created_at": &parent.created_at,
                    "next_check_at": &parent.created_at,
                    "state": "accepted",
                },
            })
            .await
            .unwrap();
        let now_ms = mongodb::bson::DateTime::now().timestamp_millis();
        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement(&RetireRequest {
                sandbox_id: &parent.id,
                owner: &parent.owner,
                op_id: "fixture-retirement",
                member: "fixture-manager",
                now_ms,
            })
            .await
            .unwrap()
        else {
            panic!("the original credential custody must seal");
        };
        assert!(harness.actions.snapshot().is_empty());
        let fixture = Self {
            database,
            store,
            parent,
            receipt,
        };
        let debt = fixture.debt().await;
        assert_eq!(debt.get_str("status").unwrap(), "pending");
        assert_eq!(
            debt.get_i64("op_fence").unwrap(),
            i64::try_from(fixture.receipt.op_fence).unwrap()
        );
        fixture
    }

    pub fn target(&self) -> crate::sandbox::native_retire::RetireTarget<'_> {
        crate::sandbox::native_retire::RetireTarget {
            sandbox_id: &self.parent.id,
            owner: &self.parent.owner,
            op_id: &self.receipt.op_id,
            write_fence: self.receipt.op_fence,
        }
    }

    pub async fn debt(&self) -> Document {
        let filter = doc! { "sandbox_id": self.parent.id.as_str(), "kind": "credential_revoke" };
        let rows = self.database.collection::<Document>("outbox_debts");
        assert_eq!(rows.count_documents(filter.clone()).await.unwrap(), 1);
        rows.find_one(filter).await.unwrap().unwrap()
    }

    pub async fn due(&self, now_ms: i64) -> Vec<crate::store::outbox_debts::DebtCandidate> {
        let shard = layer2_core::sandbox_shard_id(self.parent.id.as_str());
        self.store
            .outbox_debts()
            .due_in(&[shard], now_ms, 32)
            .await
            .unwrap()
    }

    pub async fn claim(&self, now_ms: i64) -> crate::store::outbox_debts::ClaimToken {
        use crate::store::outbox_debts::ClaimOutcome;
        let due = self.due(now_ms).await;
        assert_eq!(due.len(), 1);
        let ClaimOutcome::Claimed(claim) = self
            .store
            .outbox_debts()
            .claim_in(&due[0], "fixture-debt-worker", now_ms, now_ms + 5_000)
            .await
            .unwrap()
        else {
            panic!("the exact credential debt must be claimable");
        };
        claim
    }

    pub async fn assert_pending(&self) {
        use crate::sandbox::native_retire::RetirementPublication;

        let target = self.target();
        assert_eq!(
            self.store
                .publish_retirement(&target, self.receipt.accepted_at_ms, Duration::ZERO)
                .await
                .unwrap(),
            RetirementPublication::Pending
        );
        assert!(!self
            .store
            .check_retirement_removal(&target, None)
            .await
            .unwrap());
        let retiring = self
            .store
            .get_sandbox(&self.parent.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retiring.status, SandboxStatus::Retiring);
        assert_eq!(retiring.runtime, self.parent.runtime);
        assert!(retiring.purge_after.is_none());
    }
}
