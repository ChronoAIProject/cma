use super::*;
use crate::auth::keys::KeyIssuer;
use crate::auth::persistence::SecretValue;
use crate::outbox::credential::{
    CredentialFailure, CredentialRetirement, CredentialSettlement, ExactKeyDisposition,
    ExactKeyReceipt, ExactKeyRetirement,
};
use crate::sandbox::credential::{
    ManagedSandboxCredentials, OwnerTokenSource, RetirementAuthorityObservation,
};
use crate::sandbox::native_retire::{
    RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication, RetirementReceipt,
};
use crate::store::outbox_debts::{
    AttemptError, AttemptResult, ClaimOutcome, DebtCandidate, DebtPayload, WriteDisposition,
};
use crate::store::{MongoSandboxCredentialStore, MongoSandboxStore};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{delete, get};
use axum::{Json, Router};
use layer2_core::sandbox::store::{
    ClaimedWork, WorkAuthority, WorkAuthorityProtocol, WorkLeaseGrant,
};
use layer2_core::sandbox::work_retry::WORK_RETRY_BUDGET;
use layer2_core::sandbox::{
    RetirementAuthorityVersion, RetirementCredentialRecovery, SandboxLifecycleResult,
    SandboxRetirement, SandboxWorkLease, StoredSandboxRetirement,
};
use layer2_core::{sandbox_shard_id, CompensationDebtKind, DerivedOpKey, OutboxStatus};
use mongodb::bson::{doc, DateTime, Document};

#[path = "retirement_reauthorization_disable_tests.rs"]
mod retirement_reauthorization_disable_tests;
#[path = "retirement_reauthorization_replacement_tests.rs"]
mod retirement_reauthorization_replacement_tests;

const KEY: &str = "fixture-original-provider-key";
const MINT: &str = "mint_00000000-0000-4000-8000-000000000001";
const DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

#[derive(Clone, Copy, PartialEq, Eq)]
enum MintMode {
    Revoked,
    Pending,
    Outage,
}

struct MockIssuerState {
    owner: String,
    mint_mode: Mutex<MintMode>,
    revoke_status: Mutex<StatusCode>,
    revoke_calls: Mutex<Vec<String>>,
}

async fn mock_mint_retirement(
    State(state): State<Arc<MockIssuerState>>,
    Path(op): Path<String>,
) -> (StatusCode, Json<serde_json::Value>) {
    match *state.mint_mode.lock().unwrap() {
        MintMode::Outage => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({}))),
        MintMode::Pending => (StatusCode::ACCEPTED, Json(serde_json::json!({}))),
        MintMode::Revoked => (
            StatusCode::OK,
            Json(serde_json::json!({
                "operation_id": op,
                "owner": state.owner,
                "request_sha256": DIGEST,
                "receipt_id": "fixture-mint-revoked",
                "revision": 1,
                "state": "revoked",
                "key_id": KEY,
            })),
        ),
    }
}

async fn mock_key_revoke(
    State(state): State<Arc<MockIssuerState>>,
    Path(id): Path<String>,
) -> StatusCode {
    state.revoke_calls.lock().unwrap().push(id);
    *state.revoke_status.lock().unwrap()
}

struct MockTokens {
    observation: Mutex<Option<RetirementAuthorityObservation>>,
    baseline: Option<RetirementAuthorityVersion>,
    unavailable: AtomicBool,
}

impl MockTokens {
    fn static_grant() -> Arc<Self> {
        Arc::new(Self {
            observation: Mutex::new(Some(RetirementAuthorityObservation {
                version: RetirementAuthorityVersion {
                    grant: [1; 16],
                    scope: [3; 32],
                    granted_at_ms: 1,
                    token_generation: None,
                },
                consent_scope: [3; 32],
            })),
            baseline: None,
            unavailable: AtomicBool::new(false),
        })
    }
}

#[async_trait::async_trait]
impl OwnerTokenSource for MockTokens {
    async fn retirement_baseline(
        &self,
        _: &Sandbox,
    ) -> Result<Option<RetirementAuthorityVersion>, CredentialError> {
        Ok(self.baseline)
    }

    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        if self.unavailable.load(Ordering::SeqCst) {
            return Err("owner token service unavailable".into());
        }
        Ok(self
            .observation
            .lock()
            .unwrap()
            .map(|_| SecretValue::new("synthetic-owner-grant".into())))
    }

    async fn retirement_authority_version(
        &self,
        _: &Sandbox,
        _: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        Ok(*self.observation.lock().unwrap())
    }
}

struct ExactIssuerKey(Arc<KeyIssuer>);

#[async_trait::async_trait]
impl ExactKeyRetirement for ExactIssuerKey {
    async fn revoke_with_receipt(
        &self,
        owner: &SubjectId,
        provider_identity: &str,
        key_id: &str,
        grant: &SecretValue,
        effect_key: Option<&DerivedOpKey>,
        is_current: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<ExactKeyReceipt, CredentialFailure> {
        assert!(effect_key.is_some() && is_current());
        self.0
            .revoke(key_id, grant.expose())
            .await
            .map_err(|_| CredentialFailure::Retry(AttemptError::Unavailable))?;
        Ok(ExactKeyReceipt {
            provider_identity: provider_identity.into(),
            owner: owner.clone(),
            key_id: key_id.into(),
            receipt_id: "fixture-key-revoked".into(),
            revision: 1,
            disposition: ExactKeyDisposition::Revoked,
        })
    }
}

struct MongoCredFixture {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    custody: Arc<MongoSandboxCredentialStore>,
    parent: Sandbox,
    issuer: Arc<KeyIssuer>,
    state: Arc<MockIssuerState>,
    server: tokio::task::JoinHandle<()>,
}

impl Drop for MongoCredFixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl MongoCredFixture {
    async fn open(issued_authority: Option<RetirementAuthorityVersion>) -> Self {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let store = Arc::new(store);
        let custody = Arc::new(store.create_credential_custody_fixture().await);
        database
            .collection::<Document>("sandbox_credentials")
            .insert_one(doc! {
                "_id": "ordinary-work-writer-floor-v1",
                "document_schema_version": 3_i64,
                "protocol": "ordinary-work-renewed-v1",
            })
            .await
            .unwrap();
        let mut parent = MongoSandboxStore::retained_pause_fixture_sandbox();
        parent.updated_at = layer2_core::now_rfc3339();
        parent.credential.current.as_mut().unwrap().provider_key_id = KEY.into();
        let state = Arc::new(MockIssuerState {
            owner: parent.owner.to_string(),
            mint_mode: Mutex::new(MintMode::Revoked),
            revoke_status: Mutex::new(StatusCode::NO_CONTENT),
            revoke_calls: Mutex::new(Vec::new()),
        });
        let app = Router::new()
            .route(
                "/api/v1/api-key-issuances/{op}/retirement",
                get(mock_mint_retirement),
            )
            .route("/api/v1/api-keys/{id}", delete(mock_key_revoke))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let issuer = Arc::new(KeyIssuer::new(reqwest::Client::new(), origin, "fixture"));
        store.create_sandbox(parent.clone()).await.unwrap();
        let mut record = doc! {
            "operation_id": MINT,
            "sandbox_id": parent.id.as_str(),
            "owner": parent.owner.as_str(),
            "generation": 1_i64,
            "identity": {
                "kind": "prepared",
                "provider_identity": issuer.provider_identity(),
                "request_digest": DIGEST,
            },
            "original_holder": "fixture-create-manager",
            "original_fence": 1_i64,
            "created_at": &parent.created_at,
            "next_check_at": &parent.created_at,
            "state": "accepted",
        };
        if let Some(authority) = issued_authority {
            record.insert(
                "owner_authority",
                mongodb::bson::serialize_to_bson(&authority).unwrap(),
            );
        }
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! {
                "_id": parent.id.as_str(),
                "document_schema_version": 1_i64,
                "record": record,
            })
            .await
            .unwrap();
        database
            .collection::<Document>("sandboxes")
            .update_one(
                doc! { "_id": parent.id.as_str() },
                doc! { "$set": { "credential_issuance_fence": 1_i64 } },
            )
            .await
            .unwrap();
        Self {
            database,
            store,
            custody,
            parent,
            issuer,
            state,
            server,
        }
    }

    async fn seal(&self) -> Result<RetirementOutcome, SandboxStoreError> {
        let now_ms = DateTime::now().timestamp_millis();
        self.store
            .seal_retirement(&RetireRequest {
                sandbox_id: &self.parent.id,
                owner: &self.parent.owner,
                op_id: "fixture-owner-retirement",
                member: "fixture-sealer",
                now_ms,
            })
            .await
    }

    async fn stored(&self) -> Sandbox {
        self.store
            .get_sandbox(&self.parent.id)
            .await
            .unwrap()
            .unwrap()
    }

    async fn raw_parent(&self) -> Document {
        self.database
            .collection::<Document>("sandboxes")
            .find_one(doc! { "_id": self.parent.id.as_str() })
            .await
            .unwrap()
            .unwrap()
    }

    async fn credential_debt_doc(&self) -> Option<Document> {
        self.database
            .collection::<Document>("outbox_debts")
            .find_one(doc! {
                "sandbox_id": self.parent.id.as_str(),
                "kind": CompensationDebtKind::CredentialRevoke.as_str(),
            })
            .await
            .unwrap()
    }

    async fn due_credential_debts(&self, now_ms: i64) -> Vec<DebtCandidate> {
        self.store
            .outbox_debts()
            .due_in(&[sandbox_shard_id(self.parent.id.as_str())], now_ms, 8)
            .await
            .unwrap()
            .into_iter()
            .filter(|debt| debt.kind == CompensationDebtKind::CredentialRevoke)
            .collect()
    }

    async fn settle_home_debt(&self) {
        let now_ms = DateTime::now().timestamp_millis();
        let writer = self.store.outbox_debts();
        let candidates = writer
            .due_in(&[sandbox_shard_id(self.parent.id.as_str())], now_ms, 10)
            .await
            .unwrap();
        let home = candidates
            .iter()
            .find(|debt| debt.kind == CompensationDebtKind::HomeStorageRelease)
            .expect("expected the Sandbox's original home debt");
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(home, "fixture-retirement-worker", now_ms, now_ms + 60_000)
            .await
            .unwrap()
        else {
            panic!("expected the home debt claim");
        };
        assert_eq!(
            writer
                .finish_claim(
                    &claim,
                    AttemptResult::Settled {
                        evidence_id: "fixture-original-home-absence".into(),
                    },
                    now_ms,
                )
                .await
                .unwrap(),
            WriteDisposition::Applied(OutboxStatus::Settled)
        );
    }

    async fn make_debt_due(&self, debt_key: &str) -> i64 {
        let now_ms = DateTime::now().timestamp_millis();
        self.database
            .collection::<Document>("outbox_debts")
            .update_one(
                doc! { "_id": debt_key },
                doc! { "$set": { "next_attempt_at_ms": now_ms - 1 } },
            )
            .await
            .unwrap();
        now_ms
    }

    async fn publish(&self, receipt: &RetirementReceipt) -> RetirementPublication {
        let now_ms = DateTime::now().timestamp_millis();
        self.store
            .publish_retirement(
                &RetireTarget {
                    sandbox_id: &receipt.sandbox_id,
                    owner: &receipt.owner,
                    op_id: &receipt.op_id,
                    write_fence: receipt.op_fence,
                },
                now_ms,
                Duration::from_secs(60),
            )
            .await
            .unwrap()
    }

    async fn attempt_credential_debt(
        &self,
        debt: &DebtCandidate,
        grants: &dyn OwnerTokenSource,
        dead_letter_on_failure: bool,
    ) -> WriteDisposition {
        let now_ms = DateTime::now().timestamp_millis();
        let writer = self.store.outbox_debts();
        let ClaimOutcome::Claimed(claim) = writer
            .claim_in(debt, "fixture-outbox-worker", now_ms, now_ms + 30_000)
            .await
            .unwrap()
        else {
            panic!("expected due credential debt claim");
        };
        let DebtPayload::Credentials(targets) = &debt.payload else {
            panic!("expected credential debt payload");
        };
        let exact = ExactIssuerKey(self.issuer.clone());
        let retirement = CredentialRetirement {
            issuer: &self.issuer,
            grants,
            exact_keys: Some(&exact),
            settlement: CredentialSettlement::Receipts,
        };
        let mut outcome = Ok(Vec::new());
        for target in targets {
            let target_id = layer3_adapter::provider_request_digest(target).unwrap();
            let effect_key = debt.effect_key("revoke", &target_id);
            match retirement
                .retire_credential(&debt.owner_id, target, effect_key.as_ref(), &|| true)
                .await
            {
                Ok(receipt) => outcome.as_mut().unwrap().push(receipt),
                Err(failure) => {
                    outcome = Err(failure);
                    break;
                }
            }
        }
        let finished_ms = DateTime::now().timestamp_millis();
        let attempt_result = match outcome {
            Ok(receipts) => AttemptResult::Settled {
                evidence_id: layer3_adapter::provider_request_digest(&receipts).unwrap(),
            },
            Err(CredentialFailure::Retry(error)) if dead_letter_on_failure => {
                AttemptResult::DeadLetter { error }
            }
            Err(CredentialFailure::Retry(error)) => AttemptResult::Retry {
                next_attempt_at_ms: finished_ms + 5_000,
                error,
            },
            Err(CredentialFailure::Permanent(error)) => AttemptResult::DeadLetter { error },
            Err(CredentialFailure::CustodyLost) => panic!("unexpected custody loss"),
        };
        writer
            .finish_claim(&claim, attempt_result, finished_ms)
            .await
            .unwrap()
    }

    async fn stop_sandbox_retirement(&self, attempts: u32) -> Sandbox {
        let mut row = self.stored().await;
        let expected = row.revision;
        let lease = row.in_flight_operation().unwrap().clone();
        row.work.attempts = attempts.saturating_sub(1);
        row.work.lease = Some(SandboxWorkLease {
            holder: lease.owner_member.clone(),
            fence: lease.op_fence,
            expires_at: rfc3339_at(SystemTime::now() + Duration::from_secs(60)),
        });
        row.stop_retirement_work(&lease.owner_member, lease.op_fence)
            .unwrap();
        row.revision += 1;
        self.store.save_sandbox(expected, row).await.unwrap();
        self.stored().await
    }

    fn revoke_calls(&self) -> Vec<String> {
        self.state.revoke_calls.lock().unwrap().clone()
    }

    async fn finish(self) {
        self.database.drop().await.unwrap();
    }
}

async fn scoped_revoke(
    controller: &ManagedSandboxCredentials,
    sandbox: &Sandbox,
    key_id: &str,
) -> Result<(), CredentialError> {
    let mut claim = sandbox.clone();
    let now = SystemTime::now();
    claim.work.authority_protocol = Some(WorkAuthorityProtocol::RenewedV1);
    claim.work.lease = Some(SandboxWorkLease {
        holder: "retirement-worker".into(),
        fence: claim
            .in_flight_operation()
            .map_or(1, |lease| lease.op_fence),
        expires_at: rfc3339_at(now + Duration::from_secs(15)),
    });
    WorkAuthority::new(
        ClaimedWork::Sandbox(Box::new(claim)),
        tokio::time::Instant::now(),
    )
    .run(
        async { Ok(controller.revoke(sandbox, key_id).await) },
        || async {
            WorkLeaseGrant::new(
                rfc3339_at(SystemTime::now() + Duration::from_secs(15)),
                15_000,
            )
            .map(Some)
        },
    )
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn unavailable_or_untrusted_retirement_census_retains_authority_and_paces_retry() {
    for failure in ["census", "settlement", "owner", "source", "sandbox"] {
        let f = MongoCredFixture::open(None).await;
        match failure {
            "census" => *f.state.mint_mode.lock().unwrap() = MintMode::Outage,
            "settlement" => *f.state.mint_mode.lock().unwrap() = MintMode::Pending,
            "owner" => {
                f.database
                    .collection::<Document>("sandbox_credential_issuance")
                    .update_one(
                        doc! { "_id": f.parent.id.as_str() },
                        doc! { "$set": { "record.owner": "different-owner" } },
                    )
                    .await
                    .unwrap();
            }
            "sandbox" => {
                f.database
                    .collection::<Document>("sandbox_credential_issuance")
                    .update_one(
                        doc! { "_id": f.parent.id.as_str() },
                        doc! { "$set": { "record.sandbox_id": "different-sandbox" } },
                    )
                    .await
                    .unwrap();
            }
            "source" => {
                f.database
                    .collection::<Document>("sandboxes")
                    .update_one(
                        doc! { "_id": f.parent.id.as_str() },
                        doc! { "$set": {
                            "record.credential.source": {
                                "kind": "provided",
                                "key_sha256": "a".repeat(64),
                            },
                            "record.credential.current": mongodb::bson::Bson::Null,
                            "record.credential.delivered": false,
                        } },
                    )
                    .await
                    .unwrap();
            }
            _ => unreachable!(),
        }

        if matches!(failure, "owner" | "source" | "sandbox") {
            let before = f.stored().await;
            assert!(
                matches!(f.seal().await, Err(SandboxStoreError::Corrupt(_))),
                "{failure}"
            );
            let stored = f.stored().await;
            assert_eq!(stored, before, "{failure}");
            assert_eq!(stored.status, SandboxStatus::Active, "{failure}");
            assert!(!stored.retirement_released_owner_slot(), "{failure}");
            assert!(f.raw_parent().await.get("owner_slot_released").is_none());
            assert_eq!(stored.credential.current, before.credential.current);
            assert_eq!(stored.runtime, f.parent.runtime);
            assert!(f.credential_debt_doc().await.is_none());
            assert!(f.revoke_calls().is_empty());
        } else {
            let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
                panic!("expected seal for {failure}");
            };
            let sealed_raw = f.raw_parent().await;
            let origin = sealed_raw.get("owner_slot_release_origin").cloned();
            assert!(sealed_raw.get_bool("owner_slot_released").unwrap());
            let now_ms = DateTime::now().timestamp_millis();
            let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
            let tokens = MockTokens::static_grant();
            assert_eq!(
                f.attempt_credential_debt(&debt, tokens.as_ref(), false)
                    .await,
                WriteDisposition::Applied(OutboxStatus::Pending)
            );
            let debt_doc = f.credential_debt_doc().await.unwrap();
            assert_eq!(debt_doc.get_str("status").unwrap(), "pending");
            assert_eq!(debt_doc.get_i64("attempts").unwrap(), 1);
            assert!(debt_doc.get_i64("next_attempt_at_ms").unwrap() > now_ms);
            assert!(f.due_credential_debts(now_ms).await.is_empty());
            assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
            let blocked = f.stored().await;
            assert_eq!(blocked.status, SandboxStatus::Retiring, "{failure}");
            assert!(blocked.retirement_released_owner_slot());
            assert_eq!(
                f.raw_parent().await.get("owner_slot_release_origin"),
                origin.as_ref()
            );
            assert_eq!(blocked.credential.current, f.parent.credential.current);
            assert_eq!(blocked.runtime, f.parent.runtime);
            assert!(blocked.purge_after.is_none());
            assert!(f.revoke_calls().is_empty());
        }
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn permanent_revocation_outage_finishes_retry_budget_and_retains_custody() {
    let f = MongoCredFixture::open(None).await;
    *f.state.revoke_status.lock().unwrap() = StatusCode::SERVICE_UNAVAILABLE;
    let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
        panic!("expected retirement seal");
    };
    let origin = f
        .raw_parent()
        .await
        .get("owner_slot_release_origin")
        .cloned()
        .unwrap();
    let tokens = MockTokens::static_grant();
    let debt_key = f
        .credential_debt_doc()
        .await
        .unwrap()
        .get_str("_id")
        .unwrap()
        .to_owned();

    for attempt in 1..=WORK_RETRY_BUDGET {
        let now_ms = f.make_debt_due(&debt_key).await;
        let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
        assert_eq!(
            f.attempt_credential_debt(&debt, tokens.as_ref(), false)
                .await,
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        let debt_doc = f.credential_debt_doc().await.unwrap();
        assert_eq!(debt_doc.get_i64("attempts").unwrap(), i64::from(attempt));
        assert!(debt_doc.get_i64("next_attempt_at_ms").unwrap() > now_ms);
        assert!(f.due_credential_debts(now_ms).await.is_empty());
        let blocked = f.stored().await;
        assert_eq!(blocked.status, SandboxStatus::Retiring);
        assert!(blocked.retirement_released_owner_slot());
        assert_eq!(
            f.raw_parent().await.get("owner_slot_release_origin"),
            Some(&origin)
        );
        assert_eq!(blocked.credential.current, f.parent.credential.current);
        assert_eq!(blocked.runtime, f.parent.runtime);
        assert!(blocked.purge_after.is_none());
        assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
    }

    let now_ms = f.make_debt_due(&debt_key).await;
    let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
    assert_eq!(
        f.attempt_credential_debt(&debt, tokens.as_ref(), true)
            .await,
        WriteDisposition::Applied(OutboxStatus::DeadLetter)
    );
    let terminal = f.stop_sandbox_retirement(WORK_RETRY_BUDGET + 1).await;
    assert!(terminal.retirement_retry_exhausted());
    assert_eq!(terminal.work.attempts, WORK_RETRY_BUDGET + 1);
    assert_eq!(terminal.runtime, f.parent.runtime);
    assert!(terminal.purge_after.is_none());

    // Reopen fresh Mongo store (restarted successor worker) and verify persisted exhaustion.
    let reopened = Arc::new(
        MongoSandboxStore::open(f.database.client(), f.database.name())
            .await
            .unwrap(),
    );
    let persisted = reopened.get_sandbox(&f.parent.id).await.unwrap().unwrap();
    assert!(persisted.retirement_retry_exhausted());
    assert_eq!(persisted.work.attempts, WORK_RETRY_BUDGET + 1);
    let persisted_debt = f.credential_debt_doc().await.unwrap();
    assert_eq!(persisted_debt.get_str("status").unwrap(), "dead_letter");
    assert_eq!(
        persisted_debt.get_i64("attempts").unwrap(),
        i64::from(WORK_RETRY_BUDGET + 1)
    );
    let future_ms = DateTime::now().timestamp_millis() + 3_600_000;
    assert!(reopened
        .outbox_debts()
        .due_in(&[sandbox_shard_id(f.parent.id.as_str())], future_ms, 8)
        .await
        .unwrap()
        .iter()
        .all(|d| d.kind != CompensationDebtKind::CredentialRevoke));

    // Clear provider outage and execute explicit operator resume.
    *f.state.revoke_status.lock().unwrap() = StatusCode::NO_CONTENT;
    let retry_at = SystemTime::now() + Duration::from_secs(3_600);
    let resumed = StoredSandboxRetirement::new(reopened.clone())
        .retire(&f.parent.id, rfc3339_at(retry_at), Some(persisted.revision))
        .await
        .unwrap();
    assert!(resumed.changed);
    f.database
        .collection::<Document>("outbox_debts")
        .update_one(
            doc! { "_id": &debt_key },
            doc! { "$set": {
                "status": OutboxStatus::Pending.as_str(),
                "next_attempt_at_ms": DateTime::now().timestamp_millis() - 1,
            } },
        )
        .await
        .unwrap();
    let [due] = f
        .due_credential_debts(DateTime::now().timestamp_millis())
        .await
        .try_into()
        .unwrap();
    assert_eq!(
        f.attempt_credential_debt(&due, tokens.as_ref(), false)
            .await,
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    assert_eq!(
        f.credential_debt_doc()
            .await
            .unwrap()
            .get_str("status")
            .unwrap(),
        "settled"
    );
    // Home debt remains unsettled, so Retiring still holds runtime custody and one-time slot release.
    assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
    let settled = f.stored().await;
    assert_eq!(settled.status, SandboxStatus::Retiring);
    assert_eq!(settled.runtime, f.parent.runtime);
    assert!(settled.retirement_released_owner_slot());
    assert_eq!(
        f.raw_parent().await.get("owner_slot_release_origin"),
        Some(&origin)
    );
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn exhausted_retirement_records_unresolved_issuance_and_retains_the_slot() {
    let f = MongoCredFixture::open(None).await;
    *f.state.mint_mode.lock().unwrap() = MintMode::Outage;
    let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
        panic!("expected retirement seal with unresolved mint");
    };
    let origin = f
        .raw_parent()
        .await
        .get("owner_slot_release_origin")
        .cloned()
        .unwrap();
    let tokens = MockTokens::static_grant();
    let debt_key = f
        .credential_debt_doc()
        .await
        .unwrap()
        .get_str("_id")
        .unwrap()
        .to_owned();

    for attempt in 0..=WORK_RETRY_BUDGET {
        let now_ms = f.make_debt_due(&debt_key).await;
        let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
        let exhaust = attempt == WORK_RETRY_BUDGET;
        let expected = if exhaust {
            OutboxStatus::DeadLetter
        } else {
            OutboxStatus::Pending
        };
        assert_eq!(
            f.attempt_credential_debt(&debt, tokens.as_ref(), exhaust)
                .await,
            WriteDisposition::Applied(expected)
        );
    }
    let stored = f.stop_sandbox_retirement(WORK_RETRY_BUDGET + 1).await;
    assert!(stored.retirement_retry_exhausted());
    assert!(stored.retirement_released_owner_slot());
    assert_eq!(
        f.raw_parent().await.get("owner_slot_release_origin"),
        Some(&origin)
    );
    assert_eq!(stored.status, SandboxStatus::Retiring);
    assert_eq!(stored.runtime, f.parent.runtime);
    assert_eq!(stored.credential.current, f.parent.credential.current);
    assert!(stored.purge_after.is_none());
    assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
    let retirement = stored.in_flight_operation().unwrap();
    assert_eq!(retirement.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(retirement.op_id, receipt.op_id);
    assert_eq!(retirement.op_fence, receipt.op_fence);
    let result = SandboxLifecycleResult::observe(
        &stored,
        Some(&f.parent.updated_at),
        SystemTime::now(),
        false,
    )
    .unwrap();
    assert_eq!(result.code, Some("retirement_retry_exhausted"));
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_provider_authority_cannot_authorize_cleanup_from_empty_parent_metadata() {
    // Part A: empty parent credential metadata + custody key without issuer authority refuses seal.
    let f_refused = MongoCredFixture::open(None).await;
    f_refused
        .database
        .collection::<Document>("sandbox_credential_issuance")
        .delete_many(doc! { "_id": f_refused.parent.id.as_str() })
        .await
        .unwrap();
    f_refused
        .database
        .collection::<Document>("sandboxes")
        .update_one(
            doc! { "_id": f_refused.parent.id.as_str() },
            doc! {
                "$unset": { "credential_issuance_fence": "" },
                "$set": {
                    "record.credential.current": mongodb::bson::Bson::Null,
                    "record.credential.pending": mongodb::bson::Bson::Null,
                    "record.credential.revoke_debt": [],
                    "record.credential.delivered": false,
                },
            },
        )
        .await
        .unwrap();
    f_refused
        .database
        .collection::<Document>("sandbox_credentials")
        .insert_one(doc! {
            "_id": format!("{}:1", f_refused.parent.id.as_str()),
            "sandbox_id": f_refused.parent.id.as_str(),
            "owner": f_refused.parent.owner.as_str(),
            "provider_key_id": KEY,
            "generation": 1_i64,
        })
        .await
        .unwrap();
    let before = f_refused.stored().await;
    assert!(before.credential.current.is_none());
    assert!(before.credential.pending.is_none());
    assert!(before.credential.revoke_debt.is_empty());
    assert!(!before.credential.delivered);
    assert!(matches!(
        f_refused.seal().await,
        Err(SandboxStoreError::Corrupt(_))
    ));
    let after_refused = f_refused.stored().await;
    assert_eq!(after_refused, before);
    assert!(!after_refused.retirement_released_owner_slot());
    assert!(f_refused
        .raw_parent()
        .await
        .get("owner_slot_released")
        .is_none());
    f_refused.finish().await;

    // Part B: sealed with explicit custody, then unavailable provider authority paces retry.
    let f = MongoCredFixture::open(None).await;
    let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
        panic!("expected retirement seal");
    };
    let origin = f
        .raw_parent()
        .await
        .get("owner_slot_release_origin")
        .cloned()
        .unwrap();
    let tokens = MockTokens::static_grant();
    tokens.unavailable.store(true, Ordering::SeqCst);
    let now_ms = DateTime::now().timestamp_millis();
    let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
    assert_eq!(
        f.attempt_credential_debt(&debt, tokens.as_ref(), false)
            .await,
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let debt_doc = f.credential_debt_doc().await.unwrap();
    assert_eq!(debt_doc.get_str("status").unwrap(), "pending");
    assert_eq!(debt_doc.get_str("last_error").unwrap(), "unavailable");
    assert!(debt_doc.get_i64("next_attempt_at_ms").unwrap() > now_ms);
    assert!(f.due_credential_debts(now_ms).await.is_empty());
    assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
    let blocked = f.stored().await;
    assert_eq!(blocked.status, SandboxStatus::Retiring);
    assert!(blocked.retirement_released_owner_slot());
    assert_eq!(
        f.raw_parent().await.get("owner_slot_release_origin"),
        Some(&origin)
    );
    assert_eq!(blocked.runtime, f.parent.runtime);
    assert!(blocked.purge_after.is_none());
    assert!(f.revoke_calls().is_empty());
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn verified_reauthorization_requeues_parked_retirement_once_across_workers() {
    for lose_reply in [false, true] {
        let issued = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [3; 32],
            granted_at_ms: 1,
            token_generation: None,
        };
        let f = MongoCredFixture::open(Some(issued)).await;
        let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
            panic!("expected retirement seal");
        };
        let origin = f
            .raw_parent()
            .await
            .get("owner_slot_release_origin")
            .cloned()
            .unwrap();
        // Settle the Home debt so credential finality alone decides Retired publication.
        f.settle_home_debt().await;

        let mut parked = f.stored().await;
        let expected_rev = parked.revision;
        parked.credential.current = None;
        parked.credential.delivered = false;
        parked
            .credential
            .queue_revoke(KEY.into(), parked.updated_at.clone());
        let recovery = RetirementCredentialRecovery {
            expected_scope: [3; 32],
            newer_than_ms: issued.granted_at_ms,
            previous_token_generation: None,
            authorization_updated: false,
            admitted: None,
        };
        parked.work.retirement_credential_recovery = Some(recovery);
        parked.revision += 1;
        f.store.save_sandbox(expected_rev, parked).await.unwrap();
        let parked = f.stored().await;
        assert!(parked
            .work
            .retirement_credential_recovery
            .unwrap()
            .admitted
            .is_none());
        assert_eq!(
            parked
                .work
                .retirement_credential_recovery
                .unwrap()
                .expected_scope,
            [3; 32]
        );
        assert_eq!(parked.credential.revoke_debt.len(), 1);

        let tokens = Arc::new(MockTokens {
            observation: Mutex::new(None),
            baseline: Some(issued),
            unavailable: AtomicBool::new(false),
        });
        let controller =
            ManagedSandboxCredentials::new(f.issuer.clone(), tokens.clone(), f.custody.clone())
                .with_retirement_reauthorization(true);

        // Reject same-age grant with durable debt intact.
        let old = RetirementAuthorityVersion {
            grant: [1; 16],
            scope: [3; 32],
            granted_at_ms: recovery.newer_than_ms,
            token_generation: None,
        };
        assert!(!recovery.admits(old));
        *tokens.observation.lock().unwrap() = Some(RetirementAuthorityObservation {
            version: old,
            consent_scope: old.scope,
        });
        assert!(matches!(
            scoped_revoke(&controller, &parked, KEY).await,
            Err(CredentialError::Security(_) | CredentialError::OwnerReauthorization { .. })
        ));
        assert_eq!(
            f.stored().await.credential.revoke_debt,
            parked.credential.revoke_debt
        );

        // Reject wrong-scope grant with durable debt intact.
        let different = RetirementAuthorityVersion {
            grant: [2; 16],
            scope: [4; 32],
            granted_at_ms: recovery.newer_than_ms + 1,
            token_generation: None,
        };
        assert!(!recovery.admits(different));
        *tokens.observation.lock().unwrap() = Some(RetirementAuthorityObservation {
            version: different,
            consent_scope: different.scope,
        });
        assert!(matches!(
            scoped_revoke(&controller, &parked, KEY).await,
            Err(CredentialError::Security(_) | CredentialError::OwnerReauthorization { .. })
        ));
        assert!(f.revoke_calls().is_empty());

        // Persist the exact newer grant before either worker dispatches.
        let fresh = RetirementAuthorityVersion {
            grant: [3; 16],
            scope: [3; 32],
            granted_at_ms: different.granted_at_ms + 1,
            token_generation: None,
        };
        assert!(recovery.admits(fresh));
        let admitted_recovery = RetirementCredentialRecovery {
            admitted: Some(fresh),
            ..recovery
        };
        let mut admitted = f.stored().await;
        let rev = admitted.revision;
        admitted.work.retirement_credential_recovery = Some(admitted_recovery);
        admitted.revision += 1;
        f.store.save_sandbox(rev, admitted).await.unwrap();
        let admitted = f.stored().await;
        assert_eq!(
            admitted
                .work
                .retirement_credential_recovery
                .unwrap()
                .admitted,
            Some(fresh)
        );
        assert_eq!(
            admitted.credential.revoke_debt,
            parked.credential.revoke_debt
        );
        assert_eq!(admitted.status, SandboxStatus::Retiring);
        assert_eq!(admitted.runtime, parked.runtime);
        assert!(admitted.retirement_released_owner_slot());
        assert_eq!(
            f.raw_parent().await.get("owner_slot_release_origin"),
            Some(&origin)
        );

        *tokens.observation.lock().unwrap() = Some(RetirementAuthorityObservation {
            version: fresh,
            consent_scope: fresh.scope,
        });
        *f.state.revoke_status.lock().unwrap() = if lose_reply {
            StatusCode::SERVICE_UNAVAILABLE
        } else {
            StatusCode::NO_CONTENT
        };

        // Race two workers on the same durable debt; exactly one wins and revokes once.
        let now_ms = DateTime::now().timestamp_millis();
        let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
        let writer = f.store.outbox_debts();
        let (peer_claim, successor_claim) = tokio::join!(
            writer.claim_in(&debt, "peer", now_ms, now_ms + 30_000),
            writer.claim_in(&debt, "successor", now_ms, now_ms + 30_000),
        );
        let winner = match (peer_claim.unwrap(), successor_claim.unwrap()) {
            (ClaimOutcome::Claimed(c), ClaimOutcome::Superseded)
            | (ClaimOutcome::Superseded, ClaimOutcome::Claimed(c)) => c,
            other => panic!("expected exactly one worker claim, got {other:?}"),
        };
        let revoke_result = scoped_revoke(&controller, &admitted, KEY).await;
        assert_eq!(f.revoke_calls(), vec![KEY.to_owned()]);
        let finished_ms = DateTime::now().timestamp_millis();
        if lose_reply {
            assert!(revoke_result.is_err());
            assert_eq!(
                writer
                    .finish_claim(
                        &winner,
                        AttemptResult::Retry {
                            next_attempt_at_ms: finished_ms + 5_000,
                            error: AttemptError::Unavailable,
                        },
                        finished_ms,
                    )
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Pending)
            );
            assert_eq!(
                f.credential_debt_doc()
                    .await
                    .unwrap()
                    .get_str("status")
                    .unwrap(),
                "pending"
            );
            assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);
            let retry_ms = f.make_debt_due(&debt.debt_key).await;
            let [retry_debt] = f.due_credential_debts(retry_ms).await.try_into().unwrap();
            assert_eq!(
                f.attempt_credential_debt(&retry_debt, tokens.as_ref(), false)
                    .await,
                WriteDisposition::Applied(OutboxStatus::Pending)
            );
            let ambiguous = f.stored().await;
            assert_eq!(
                ambiguous.credential.revoke_debt,
                parked.credential.revoke_debt
            );
            assert_eq!(ambiguous.status, SandboxStatus::Retiring);
            assert!(ambiguous.retirement_released_owner_slot());
            assert_eq!(
                f.raw_parent().await.get("owner_slot_release_origin"),
                Some(&origin)
            );
        } else {
            revoke_result.unwrap();
            assert_eq!(
                writer
                    .finish_claim(
                        &winner,
                        AttemptResult::Settled {
                            evidence_id: "fixture-reauthorized-revoke".into(),
                        },
                        finished_ms,
                    )
                    .await
                    .unwrap(),
                WriteDisposition::Applied(OutboxStatus::Settled)
            );
            let mut cleared = f.stored().await;
            let rev = cleared.revision;
            cleared.work.retirement_credential_recovery = None;
            cleared.revision += 1;
            f.store.save_sandbox(rev, cleared).await.unwrap();
            assert!(matches!(
                f.publish(&receipt).await,
                RetirementPublication::Retired { .. }
            ));
            let retired = f.stored().await;
            assert_eq!(retired.status, SandboxStatus::Retired);
            assert_eq!(
                f.raw_parent().await.get("owner_slot_release_origin"),
                Some(&origin)
            );
        }
        f.finish().await;
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn operator_can_resume_waiting_retirement_without_clearing_debt() {
    let f = MongoCredFixture::open(None).await;
    let RetirementOutcome::Sealed(_) = f.seal().await.unwrap() else {
        panic!("expected retirement seal");
    };
    let mut parked = f.stored().await;
    let rev = parked.revision;
    parked.credential.current = None;
    parked.credential.delivered = false;
    parked
        .credential
        .queue_revoke(KEY.into(), parked.updated_at.clone());
    parked.work.retirement_credential_recovery = Some(RetirementCredentialRecovery {
        expected_scope: [3; 32],
        newer_than_ms: 1,
        previous_token_generation: None,
        authorization_updated: false,
        admitted: None,
    });
    parked.revision += 1;
    f.store.save_sandbox(rev, parked).await.unwrap();
    let parked = f.stored().await;
    let retirement = StoredSandboxRetirement::new(f.store.clone());
    let at = parked.updated_at.clone();
    assert!(retirement
        .retire(&parked.id, at.clone(), Some(parked.revision - 1))
        .await
        .is_err());
    assert!(
        !retirement
            .retire(&parked.id, at.clone(), None)
            .await
            .unwrap()
            .changed
    );
    let resumed = retirement
        .retire(&parked.id, at, Some(parked.revision))
        .await
        .unwrap();
    assert!(resumed.changed);
    assert!(resumed
        .sandbox
        .work
        .retirement_credential_recovery
        .is_none());
    assert_eq!(
        resumed.sandbox.credential.revoke_debt,
        parked.credential.revoke_debt
    );
    assert!(f.credential_debt_doc().await.is_some());
    f.finish().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn missing_owner_credential_without_issuance_scope_stays_parked_for_operations() {
    let f = MongoCredFixture::open(None).await;
    let RetirementOutcome::Sealed(receipt) = f.seal().await.unwrap() else {
        panic!("expected retirement seal");
    };
    let tokens = Arc::new(MockTokens {
        observation: Mutex::new(None),
        baseline: None,
        unavailable: AtomicBool::new(false),
    });
    let controller =
        ManagedSandboxCredentials::new(f.issuer.clone(), tokens.clone(), f.custody.clone())
            .with_retirement_reauthorization(true);
    let mut row = f.stored().await;
    let rev = row.revision;
    row.credential.current = None;
    row.credential.delivered = false;
    row.credential
        .queue_revoke(KEY.into(), row.updated_at.clone());
    row.revision += 1;
    f.store.save_sandbox(rev, row).await.unwrap();
    let retiring = f.stored().await;
    assert!(matches!(
        scoped_revoke(&controller, &retiring, KEY).await,
        Err(CredentialError::Security(_))
    ));
    let now_ms = DateTime::now().timestamp_millis();
    let [debt] = f.due_credential_debts(now_ms).await.try_into().unwrap();
    let ClaimOutcome::Claimed(claim) = f
        .store
        .outbox_debts()
        .claim_in(&debt, "fixture-outbox-worker", now_ms, now_ms + 30_000)
        .await
        .unwrap()
    else {
        panic!("expected credential debt claim");
    };
    assert_eq!(
        f.store
            .outbox_debts()
            .finish_claim(
                &claim,
                AttemptResult::DeadLetter {
                    error: AttemptError::AuthorityMismatch,
                },
                DateTime::now().timestamp_millis(),
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::DeadLetter)
    );
    let parked = f.stop_sandbox_retirement(WORK_RETRY_BUDGET + 1).await;
    assert!(parked.retirement_retry_exhausted());
    assert!(parked.work.retirement_credential_recovery.is_none());
    assert_eq!(parked.credential.revoke_debt.len(), 1);
    assert_eq!(
        f.credential_debt_doc()
            .await
            .unwrap()
            .get_str("status")
            .unwrap(),
        "dead_letter"
    );
    assert_eq!(f.publish(&receipt).await, RetirementPublication::Pending);

    // Even a later owner grant leaves the row parked and dispatches no revoke.
    *tokens.observation.lock().unwrap() = Some(RetirementAuthorityObservation {
        version: RetirementAuthorityVersion {
            grant: [2; 16],
            scope: [3; 32],
            granted_at_ms: u64::MAX,
            token_generation: None,
        },
        consent_scope: [3; 32],
    });
    let later_ms = DateTime::now().timestamp_millis() + 3_600_000;
    assert!(f.due_credential_debts(later_ms).await.is_empty());
    let worker = native_suspension_tests::sealed_retirement_worker(f.store.clone()).await;
    assert_eq!(
        worker
            .run_due(SystemTime::now() + Duration::from_secs(3_600))
            .await
            .unwrap(),
        0
    );
    assert!(f.stored().await.retirement_retry_exhausted());
    assert!(f.revoke_calls().is_empty());
    f.finish().await;
}

async fn park_for_owner_reauthorization(h: &Harness, issued_scope_known: bool) -> Sandbox {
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
