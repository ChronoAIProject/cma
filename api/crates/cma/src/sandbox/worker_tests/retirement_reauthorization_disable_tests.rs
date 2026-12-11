use super::*;
use crate::auth::{keys::KeyIssuer, persistence::SecretValue};
use crate::outbox::{
    credential::{deliver, CredentialFailure, CredentialSettlement},
    worker::CredentialEffects,
};
use crate::sandbox::{
    native_retire::{RetireRequest, RetirementOutcome, RetirementReceipt},
    CredentialError, CredentialMaterial, OwnerTokenSource, RetirementAuthorityObservation,
};
use crate::store::{
    outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, ClaimToken, DebtCandidate, DebtPayload,
        WriteDisposition,
    },
    MongoSandboxCredentialStore, MongoSandboxStore,
};
use axum::{
    extract::State,
    http::StatusCode,
    routing::{delete, get},
    Json, Router,
};
use layer2_core::{
    sandbox::{RetirementAuthorityVersion, SandboxCredentialAuthority},
    sandbox_shard_id, CompensationDebtKind, OutboxStatus, SubjectId,
};
use mongodb::bson::{doc, Document};
use serde_json::{json, Value};

const MINT: &str = "mint_00000000-0000-4000-8000-000000000001";
const KEY: &str = "fixture-original-retirement-key";

#[derive(Default)]
struct Issuer {
    calls: Mutex<Vec<&'static str>>,
    revoked: AtomicBool,
}

async fn list_keys(State(issuer): State<Arc<Issuer>>) -> Json<Value> {
    issuer.calls.lock().unwrap().push("list");
    let keys = if issuer.revoked.load(Ordering::SeqCst) {
        Vec::new()
    } else {
        vec![json!({ "id": KEY, "name": format!("cma:fixture:{MINT}") })]
    };
    Json(json!({ "keys": keys }))
}

async fn revoke_key(State(issuer): State<Arc<Issuer>>) -> StatusCode {
    // The sealed Mint and Key targets can both address the same issued key.
    let (call, status) = if issuer.revoked.swap(true, Ordering::SeqCst) {
        ("delete_already_absent", StatusCode::NOT_FOUND)
    } else {
        ("delete_removed_key", StatusCode::NO_CONTENT)
    };
    issuer.calls.lock().unwrap().push(call);
    status
}

#[derive(Default)]
struct Grant(Mutex<Option<RetirementAuthorityVersion>>);

#[async_trait::async_trait]
impl OwnerTokenSource for Grant {
    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .is_some()
            .then(|| SecretValue::new("fixture-owner-grant".into())))
    }

    async fn retirement_token(&self, sandbox: &Sandbox) -> Result<Option<SecretValue>, String> {
        self.token_for(&sandbox.owner).await
    }

    async fn retirement_authority_version(
        &self,
        _: &Sandbox,
        _: &SecretValue,
    ) -> Result<Option<RetirementAuthorityObservation>, CredentialError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .map(|version| RetirementAuthorityObservation {
                consent_scope: version.scope,
                version,
            }))
    }
}

pub(super) struct ReauthorizationFixture {
    database: mongodb::Database,
    store: MongoSandboxStore,
    receipt: RetirementReceipt,
    key: String,
    provider: Arc<Issuer>,
    issuer: Arc<KeyIssuer>,
    grant: Arc<Grant>,
    server: tokio::task::JoinHandle<()>,
}

impl ReauthorizationFixture {
    pub(super) async fn open(id: &str, original: Option<RetirementAuthorityVersion>) -> Self {
        let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
        let seed = store.seed_native_retirement_fixture(id).await;
        let parent = store.get_sandbox(&seed.sandbox_id).await.unwrap().unwrap();

        let provider = Arc::new(Issuer::default());
        let router = Router::new()
            .route("/api/v1/api-keys", get(list_keys))
            .route(&format!("/api/v1/api-keys/{KEY}"), delete(revoke_key))
            .with_state(provider.clone());
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let issuer = Arc::new(KeyIssuer::new(
            reqwest::Client::new(),
            format!("http://{}", listener.local_addr().unwrap()),
            "fixture",
        ));
        let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });

        let mut issuance = doc! {
            "operation_id": MINT, "sandbox_id": id, "owner": seed.owner.as_str(),
            "generation": 1_i64, "original_holder": "fixture-create", "original_fence": 1_i64,
            "created_at": &seed.created_at, "next_check_at": &seed.created_at, "state": "accepted",
            "identity": {
                "kind": "prepared",
                "provider_identity": issuer.provider_identity(),
                "request_digest": "b".repeat(64),
            },
        };
        if let Some(original) = original {
            issuance.insert(
                "owner_authority",
                mongodb::bson::serialize_to_document(&original).unwrap(),
            );
        }
        database
            .collection::<Document>("sandbox_credential_issuance")
            .insert_one(doc! { "_id": id, "document_schema_version": 1_i64, "record": issuance })
            .await
            .unwrap();
        MongoSandboxCredentialStore::open_maintenance_fixture(database.client(), database.name())
            .await
            .seed_managed_material_fixture(&CredentialMaterial {
                source: parent.credential.source.clone(),
                github_route: None,
                sandbox_id: seed.sandbox_id.clone(),
                owner: seed.owner.clone(),
                authority: SandboxCredentialAuthority {
                    generation: 1,
                    provider_key_id: KEY.into(),
                    provider_state_version: 1,
                    issued_at: "2025-03-01T00:00:00Z".into(),
                    expires_at: "2025-03-02T00:00:00Z".into(),
                    grant_fingerprint: "e".repeat(64),
                },
                value: SecretValue::new("fixture-original-key-material".into()),
            })
            .await;

        let RetirementOutcome::Sealed(receipt) = store
            .seal_retirement(&RetireRequest {
                sandbox_id: &seed.sandbox_id,
                owner: &seed.owner,
                op_id: "fixture-reauthorization-retire",
                member: "fixture-sealer",
                now_ms: store.outbox_debts().server_time_ms().await.unwrap(),
            })
            .await
            .unwrap()
        else {
            panic!("the original retirement must seal");
        };
        let outbox = store.outbox_debts();
        let due = outbox
            .due_in(
                &[sandbox_shard_id(id)],
                outbox.server_time_ms().await.unwrap(),
                8,
            )
            .await
            .unwrap();
        let credential = due
            .into_iter()
            .find(|row| row.kind == CompensationDebtKind::CredentialRevoke)
            .unwrap();
        assert_eq!(credential.sealed_grant, original);
        let fixture = Self {
            database,
            store,
            receipt,
            key: credential.debt_key,
            provider,
            issuer,
            grant: Arc::new(Grant::default()),
            server,
        };
        fixture.assert_slot_released().await;
        fixture
    }

    pub(super) async fn claim(&self, member: &str) -> (DebtCandidate, ClaimToken) {
        let store = self.store.outbox_debts();
        let now = store.server_time_ms().await.unwrap();
        let row = store
            .due_in(&[self.shard()], now, 8)
            .await
            .unwrap()
            .into_iter()
            .find(|row| row.debt_key == self.key)
            .unwrap();
        let ClaimOutcome::Claimed(claim) = store
            .claim_in(&row, member, now, now + 60_000)
            .await
            .unwrap()
        else {
            panic!("exact credential debt must be claimable");
        };
        assert_eq!(claim.invalid(), None);
        (row, claim)
    }

    pub(super) async fn effect(
        &self,
        row: &DebtCandidate,
        recovery: bool,
    ) -> Result<AttemptResult, CredentialFailure> {
        let DebtPayload::Credentials(targets) = &row.payload else {
            panic!("seal must carry its original credential targets");
        };
        deliver(
            Some(&CredentialEffects {
                issuer: self.issuer.clone(),
                grants: self.grant.clone(),
                exact_keys: None,
                settlement: CredentialSettlement::DirectRevocation,
                reauthorization_recovery: recovery,
            }),
            &self.store.outbox_debts(),
            row,
            targets,
            &|| true,
        )
        .await
    }

    pub(super) async fn finish_claim(
        &self,
        claim: &ClaimToken,
        result: AttemptResult,
    ) -> WriteDisposition {
        let outbox = self.store.outbox_debts();
        let now = outbox.server_time_ms().await.unwrap();
        outbox.finish_claim(claim, result, now).await.unwrap()
    }

    pub(super) async fn park(&self) -> Document {
        let (row, claim) = self.claim("fixture-original-owner").await;
        assert_eq!(
            self.effect(&row, true).await,
            Err(CredentialFailure::Retry(
                AttemptError::ReauthorizationRequired
            ))
        );
        let due = self.store.outbox_debts().server_time_ms().await.unwrap() + 100;
        assert_eq!(
            self.finish_claim(
                &claim,
                AttemptResult::Retry {
                    next_attempt_at_ms: due,
                    error: AttemptError::ReauthorizationRequired,
                }
            )
            .await,
            WriteDisposition::Applied(OutboxStatus::Pending)
        );
        wait_for_outbox_due(&self.store.outbox_debts(), due).await;
        self.row().await
    }

    pub(super) fn callback(&self, grant: RetirementAuthorityVersion) {
        *self.grant.0.lock().unwrap() = Some(grant);
    }

    pub(super) async fn row(&self) -> Document {
        self.database
            .collection(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
            .find_one(doc! { "_id": &self.key })
            .await
            .unwrap()
            .unwrap()
    }

    pub(super) async fn custody_count(&self) -> u64 {
        self.database
            .collection::<Document>("sandbox_credentials")
            .count_documents(doc! { "sandbox_id": self.receipt.sandbox_id.as_str() })
            .await
            .unwrap()
    }

    pub(super) fn calls(&self) -> Vec<&'static str> {
        self.provider.calls.lock().unwrap().clone()
    }

    pub(super) async fn assert_slot_released(&self) {
        let sandbox = self
            .store
            .get_sandbox(&self.receipt.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(sandbox.status, SandboxStatus::Retiring);
        let lease = sandbox
            .in_flight_operation()
            .expect("the numbered Retire remains active");
        assert_eq!(lease.op_id, self.receipt.op_id);
        assert_eq!(lease.op_fence, self.receipt.op_fence);
        let capacity = self
            .store
            .owner_capacity(&self.receipt.owner)
            .await
            .unwrap();
        assert!(capacity.counts.is_empty());
        assert_eq!(capacity.retiring_released, 1);
    }

    fn shard(&self) -> u16 {
        sandbox_shard_id(self.receipt.sandbox_id.as_str())
    }

    pub(super) async fn finish(self) {
        self.server.abort();
        self.database.drop().await.unwrap();
    }
}

pub(super) fn assert_same_debt(original: &Document, observed: &Document) {
    for field in [
        "_id",
        "payload",
        "op_id",
        "op_fence",
        "owner_id",
        "sandbox_id",
        "next_attempt_at_ms",
    ] {
        assert_eq!(observed.get(field), original.get(field), "{field}");
    }
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn disabling_reauthorization_restores_stopped_retirement() {
    let fixture = ReauthorizationFixture::open("sbx_k1_disabled_reauthorization", None).await;
    let parked = fixture.park().await;
    assert!(parked.get("claim").is_none());
    fixture.callback(RetirementAuthorityVersion {
        grant: [2; 16],
        scope: [3; 32],
        granted_at_ms: 2,
        token_generation: Some(8),
    });
    let (row, claim) = fixture.claim("fixture-disabled-worker").await;
    assert!(row.reauthorization_parked);
    let hold = fixture.effect(&row, false).await.unwrap();
    assert_eq!(
        hold,
        AttemptResult::Hold {
            error: AttemptError::ReauthorizationRequired
        }
    );
    assert_eq!(
        fixture.finish_claim(&claim, hold).await,
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let held = fixture.row().await;
    assert_same_debt(&parked, &held);
    assert_eq!(
        held.get_document("hold")
            .unwrap()
            .get_str("reason")
            .unwrap(),
        "reauthorization_required"
    );
    assert!(held.get("claim").is_none() && held.get("reauthorization_admission").is_none());
    assert_eq!(
        held.get_i64("claim_revision").unwrap(),
        parked.get_i64("claim_revision").unwrap() + 1
    );
    assert_eq!(fixture.custody_count().await, 1);
    fixture.assert_slot_released().await;

    let store = fixture.store.outbox_debts();
    let later = store.server_time_ms().await.unwrap() + 60_000;
    assert!(store
        .due_in(&[fixture.shard()], later, 8)
        .await
        .unwrap()
        .iter()
        .all(|row| row.debt_key != fixture.key));
    assert_eq!(fixture.row().await, held);
    assert!(fixture.calls().is_empty());

    let operator = SubjectId::new("fixture-operator");
    let resumed_at = store.server_time_ms().await.unwrap();
    assert_eq!(
        store
            .resume_held(&fixture.key, claim.revision - 1, &operator, resumed_at)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(
        store
            .resume_held(&fixture.key, claim.revision, &operator, resumed_at)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    let resumed = fixture.row().await;
    for field in [
        "_id",
        "payload",
        "op_id",
        "op_fence",
        "owner_id",
        "sandbox_id",
    ] {
        assert_eq!(resumed.get(field), held.get(field), "{field}");
    }
    assert!(resumed.get("hold").is_none());
    assert_eq!(
        resumed
            .get_document("hold_release")
            .unwrap()
            .get_str("by")
            .unwrap(),
        operator.as_str()
    );
    assert_eq!(fixture.custody_count().await, 1);
    fixture.assert_slot_released().await;
    assert!(fixture.calls().is_empty());
    fixture.finish().await;
}
