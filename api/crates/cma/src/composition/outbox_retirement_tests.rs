//! Without issuer receipts, a sealed retirement's credential debt settles
//! through the production Outbox composition by direct revocation, replays a
//! lost confirmation idempotently, and lets the parent publish Retired. Without
//! automated owner reauthorization recovery, a debt parked for reauthorization
//! with a live key is held until an operator resumes it, whatever grant a
//! later callback brings.

use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
    Json, Router,
};
use layer2_core::{
    sandbox::{store::SandboxStore, Sandbox, SandboxCredentialAuthority, SandboxStatus},
    sandbox_shard_id, CompensationDebtKind, OutboxStatus, SubjectId,
};
use mongodb::bson::{doc, DateTime, Document};
use serde_json::json;

use super::tests::{await_rows, Grants, NativeHomes, GRANT};
use super::*;
use crate::{
    agent_manager::relay::WorkKind,
    auth::persistence::SecretValue,
    outbox::{credential::CredentialSettlement, worker::OutboxWorker},
    sandbox::{
        native_retire::{
            RetireRequest, RetireTarget, RetirementOutcome, RetirementPublication,
            RetirementReceipt,
        },
        CredentialMaterial, OwnerTokenSource,
    },
    shutdown::ShutdownCoordinator,
    store::{
        outbox_debts::{
            AttemptResult, ClaimOutcome, CredentialTarget, DebtCandidate, DebtPayload,
            WriteDisposition, WriterError,
        },
        MongoSandboxCredentialStore, MongoSandboxStore,
    },
    worker_supervision::{Activity, Workers},
};

// Issuance custody accepts only canonical mint operation identities.
const MINT: &str = "mint_00000000-0000-4000-8000-000000000001";
const ISSUED: &str = "fixture-issued-key";
const DIGEST: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const RETENTION: Duration = Duration::from_secs(60);

#[path = "outbox_custody_tests.rs"]
mod custody_settlement;
#[path = "outbox_expiry_tests.rs"]
mod expiry;
#[path = "outbox_readmission_tests.rs"]
mod readmission;

/// An issuer that serves only key creation, listing and deletion, as the
/// deployed NyxID does. It counts every request and records any it cannot serve.
#[derive(Default)]
struct KeyOnlyIssuer {
    keys: Mutex<BTreeMap<String, String>>,
    deletes: Mutex<Vec<(String, u16)>>,
    unsupported: Mutex<Vec<String>>,
    requests: AtomicUsize,
    lose_confirmation: AtomicBool,
    lose_next_listing: AtomicBool,
    lost_listings: AtomicUsize,
}

async fn issue(State(issuer): State<Arc<KeyOnlyIssuer>>, request: Request) -> Response {
    issuer.requests.fetch_add(1, Ordering::SeqCst);
    let authorized = request
        .headers()
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        == Some(&*format!("Bearer {GRANT}"));
    let path = request.uri().path().to_owned();
    if request.method() == Method::DELETE
        && path == format!("/oauth/client-keys/{ISSUED}")
        && request
            .headers()
            .get("authorization")
            .is_some_and(|value| value == "Basic Y2xpZW50OmZpeHR1cmU=")
    {
        issuer.keys.lock().unwrap().remove(ISSUED);
        issuer.deletes.lock().unwrap().push((ISSUED.into(), 200));
        return StatusCode::OK.into_response();
    }
    if !authorized {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match (request.method().clone(), path.as_str()) {
        (Method::GET, "/api/v1/api-keys") => {
            if issuer.lose_next_listing.swap(false, Ordering::SeqCst) {
                issuer.lost_listings.fetch_add(1, Ordering::SeqCst);
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            let keys: Vec<_> = issuer
                .keys
                .lock()
                .unwrap()
                .iter()
                .map(|(id, name)| json!({"id": id, "name": name}))
                .collect();
            Json(json!({ "keys": keys })).into_response()
        }
        (Method::DELETE, deleted) if deleted.starts_with("/api/v1/api-keys/") => {
            let id = deleted.trim_start_matches("/api/v1/api-keys/").to_owned();
            let removed = issuer.keys.lock().unwrap().remove(&id).is_some();
            // When asked, the confirmation after the first deletion is lost once.
            if removed && issuer.lose_confirmation.swap(false, Ordering::SeqCst) {
                issuer.lose_next_listing.store(true, Ordering::SeqCst);
            }
            let status = if removed {
                StatusCode::NO_CONTENT
            } else {
                StatusCode::NOT_FOUND
            };
            issuer.deletes.lock().unwrap().push((id, status.as_u16()));
            status.into_response()
        }
        _ => {
            issuer
                .unsupported
                .lock()
                .unwrap()
                .push(request.uri().to_string());
            StatusCode::NOT_FOUND.into_response()
        }
    }
}

/// The owner's grant source. It has no grant until the owner's callback.
#[derive(Default)]
struct Callback {
    granted: AtomicBool,
    asked: AtomicUsize,
}

#[async_trait::async_trait]
impl OwnerTokenSource for Callback {
    async fn retirement_access(
        &self,
        _: &SubjectId,
    ) -> Option<cma_auth::person_access::StoredAccess> {
        use cma_auth::person_access::StoredAccess;
        Some(if self.granted.load(Ordering::SeqCst) {
            StoredAccess::Working
        } else {
            StoredAccess::Absent
        })
    }

    async fn token_for(&self, _: &SubjectId) -> Result<Option<SecretValue>, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(self
            .granted
            .load(Ordering::SeqCst)
            .then(|| SecretValue::new(GRANT.into())))
    }
}

struct Sealed {
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    receipt: RetirementReceipt,
    credential: DebtCandidate,
    ledger: Arc<KeyOnlyIssuer>,
    issuer: Arc<KeyIssuer>,
    base: String,
    server: tokio::task::JoinHandle<()>,
}

impl Sealed {
    fn target(&self) -> RetireTarget<'_> {
        RetireTarget {
            sandbox_id: &self.receipt.sandbox_id,
            owner: &self.receipt.owner,
            op_id: &self.receipt.op_id,
            write_fence: self.receipt.op_fence,
        }
    }

    fn rows(&self) -> mongodb::Collection<Document> {
        self.database
            .collection(cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS)
    }

    async fn debt(&self) -> Document {
        self.rows()
            .find_one(doc! {"_id": &self.credential.debt_key})
            .await
            .unwrap()
            .unwrap()
    }

    async fn await_debt(&self, ready: impl Fn(&Document) -> bool) -> Document {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let row = self.debt().await;
                if ready(&row) {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("the credential debt reaches the awaited state")
    }

    /// Local credential material still held for this Sandbox.
    async fn custody_rows(&self) -> u64 {
        self.database
            .collection::<Document>("sandbox_credentials")
            .count_documents(doc! {"sandbox_id": self.receipt.sandbox_id.as_str()})
            .await
            .unwrap()
    }

    async fn publish(&self) -> RetirementPublication {
        let now = DateTime::now().timestamp_millis();
        self.store
            .publish_retirement(&self.target(), now, RETENTION)
            .await
            .unwrap()
    }

    /// Settled parents publish Retired and the issuer keeps unrelated keys.
    async fn assert_retired(self) {
        let RetirementPublication::Retired { purge_after } = self.publish().await else {
            panic!("every original obligation is settled");
        };
        let retired = self
            .store
            .get_sandbox(&self.receipt.sandbox_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(retired.status, SandboxStatus::Retired);
        assert_eq!(retired.purge_after.as_deref(), Some(purge_after.as_str()));
        assert_eq!(
            self.custody_rows().await,
            0,
            "settlement finalized the exact retired local custody"
        );
        assert_eq!(
            self.ledger
                .keys
                .lock()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                "fixture-personal-key".to_owned(),
                "fixture-sibling-key".to_owned()
            ]
        );
        assert!(
            self.ledger.unsupported.lock().unwrap().is_empty(),
            "direct revocation uses only key listing and deletion: {:?}",
            self.ledger.unsupported.lock().unwrap()
        );
        self.server.abort();
        self.database.drop().await.unwrap();
    }
}

/// Managed material for the original issued key at one custody generation.
fn material(parent: &Sandbox, generation: u64) -> CredentialMaterial {
    CredentialMaterial {
        source: parent.credential.source.clone(),
        github_route: None,
        sandbox_id: parent.id.clone(),
        owner: parent.owner.clone(),
        authority: SandboxCredentialAuthority {
            generation,
            provider_key_id: ISSUED.into(),
            provider_state_version: 1,
            issued_at: "2025-03-01T00:00:00Z".into(),
            expires_at: "2025-03-02T00:00:00Z".into(),
            grant_fingerprint: "e".repeat(64),
        },
        value: SecretValue::new("synthetic-custody-value".into()),
    }
}

async fn custody(database: &mongodb::Database) -> MongoSandboxCredentialStore {
    MongoSandboxCredentialStore::open_maintenance_fixture(database.client(), database.name()).await
}

/// Seal a native retirement owing its original accepted mint and the key it
/// issued, then settle its home so only the credential debt holds the parent.
async fn sealed(id: &str) -> Sealed {
    sealed_with(id, None).await
}

/// As [`sealed`], with the original owner grant recorded on the issuance.
async fn sealed_with(
    id: &str,
    original: Option<layer2_core::sandbox::RetirementAuthorityVersion>,
) -> Sealed {
    seal_with_expiry(id, original, Some(-24 * 60)).await
}

/// By default the issuer fixture's key remains live. Expiry cases supply the
/// number of minutes before the database clock, or an absent bound.
async fn seal_with_expiry(
    id: &str,
    original: Option<layer2_core::sandbox::RetirementAuthorityVersion>,
    minutes_ago: Option<i64>,
) -> Sealed {
    let (database, store) = MongoSandboxStore::open_routed_retirement_fixture().await;
    let store = Arc::new(store);
    let member = store.seed_native_retirement_fixture(id).await;
    let (sandbox_id, owner) = (member.sandbox_id.clone(), member.owner.clone());

    let ledger = Arc::new(KeyOnlyIssuer::default());
    ledger.keys.lock().unwrap().extend([
        (ISSUED.to_owned(), format!("cma:fixture:{MINT}")),
        (
            "fixture-sibling-key".to_owned(),
            "cma:fixture:fixture-sibling-mint".to_owned(),
        ),
        ("fixture-personal-key".to_owned(), "personal".to_owned()),
    ]);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router = Router::new().fallback(issue).with_state(ledger.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let issuer = Arc::new(KeyIssuer::new(reqwest::Client::new(), &base, "fixture"));

    // The original accepted mint and the key it issued, under this issuer.
    let mut record = doc! {
        "operation_id": MINT, "sandbox_id": sandbox_id.as_str(),
        "owner": owner.as_str(), "generation": 1_i64,
        "identity": { "kind": "prepared", "provider_identity": issuer.provider_identity(),
                      "request_digest": DIGEST },
        "original_holder": "fixture-create-manager", "original_fence": 1_i64,
        "created_at": &member.created_at, "next_check_at": &member.created_at,
        "state": "accepted",
    };
    if let Some(original) = original {
        let grant = mongodb::bson::serialize_to_document(&original).unwrap();
        record.insert("owner_authority", grant);
    }
    database
        .collection::<Document>("sandbox_credential_issuance")
        .insert_one(doc! {
            "_id": sandbox_id.as_str(), "document_schema_version": 1_i64, "record": record,
        })
        .await
        .unwrap();
    let parent = store.get_sandbox(&sandbox_id).await.unwrap().unwrap();
    let mut material = material(&parent, 1);
    let now = store.outbox_debts().server_time_ms().await.unwrap();
    material.authority.issued_at = member.created_at.clone();
    material.authority.expires_at = {
        let minutes = minutes_ago.unwrap_or(-24 * 60);
        let expiry = now - minutes * 60_000;
        layer2_core::rfc3339_at(
            std::time::UNIX_EPOCH + Duration::from_millis(u64::try_from(expiry).unwrap()),
        )
    };
    custody(&database)
        .await
        .seed_managed_material_fixture(&material)
        .await;

    if minutes_ago.is_none() {
        // Exercise historical custody without a stored bound. New managed
        // material always requires a valid, finite expiry.
        let stripped = database
            .collection::<Document>("sandbox_credentials")
            .update_one(
                doc! {"sandbox_id": sandbox_id.as_str()},
                doc! {"$unset": {"expires_at": ""}},
            )
            .await
            .unwrap();
        assert_eq!(stripped.modified_count, 1);
    }

    let request = RetireRequest {
        sandbox_id: &sandbox_id,
        owner: &owner,
        op_id: "fixture-owner-retirement",
        member: "fixture-first-manager",
        now_ms: DateTime::now().timestamp_millis(),
    };
    let RetirementOutcome::Sealed(receipt) = store.seal_retirement(&request).await.unwrap() else {
        panic!("the fixture admits one initial seal");
    };
    let outbox = store.outbox_debts();
    let now = DateTime::now().timestamp_millis();
    let candidates = outbox
        .due_in(&[sandbox_shard_id(sandbox_id.as_str())], now, 8)
        .await
        .unwrap();
    assert_eq!(candidates.len(), 2);
    let (credentials, homes): (Vec<_>, Vec<_>) = candidates
        .into_iter()
        .partition(|candidate| candidate.kind == CompensationDebtKind::CredentialRevoke);
    let (Some(credential), Some(home)) = (credentials.into_iter().next(), homes.first()) else {
        panic!("the seal owes one credential and one home obligation");
    };
    assert!(!credential.reauthorization_parked);
    let DebtPayload::Credentials(targets) = &credential.payload else {
        panic!("the seal captures the exact credential targets");
    };
    let identity = issuer.provider_identity();
    assert_eq!(targets.len(), 2);
    assert!(targets.contains(&CredentialTarget::Mint {
        mint_op_id: MINT.into(),
        provider_identity: identity.clone(),
        request_digest: DIGEST.into(),
    }));
    assert!(targets.contains(&CredentialTarget::Key {
        provider_identity: identity,
        provider_key_id: ISSUED.into(),
    }));

    // Home release through the production adapter is proved by the composition
    // E2E; this fixture's home settles before any worker starts.
    let ClaimOutcome::Claimed(claim) = outbox
        .claim_in(home, "fixture-home-worker", now, now + 60_000)
        .await
        .unwrap()
    else {
        panic!("the original home obligation must be claimable");
    };
    assert_eq!(
        outbox
            .finish_claim(
                &claim,
                AttemptResult::Settled {
                    evidence_id: "fixture-home-absent".into()
                },
                now
            )
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Settled)
    );
    let sealed = Sealed {
        database,
        store,
        receipt,
        credential,
        ledger,
        issuer,
        base,
        server,
    };
    assert_eq!(
        sealed.publish().await,
        RetirementPublication::Pending,
        "the credential obligation still holds the parent"
    );
    sealed
}

struct Running {
    shutdown: ShutdownCoordinator,
    activity: Activity,
}

impl Running {
    async fn stop(self) {
        assert_eq!(self.shutdown.drain().await, 0);
        assert_eq!(self.activity.snapshot().state, "stopped");
    }
}

/// Compose exactly what production composes with receipts disabled, as one
/// process generation, and wake it for the sealed parent.
fn start(f: &Sealed, grants: Arc<dyn OwnerTokenSource>, reauthorization: bool) -> Running {
    let local = "fixture-member";
    let crate::composition::agent_manager::ShardRouting {
        dispatch,
        membership,
        ..
    } = crate::composition::agent_manager::shard_routing(
        local,
        "https://example.invalid",
        None,
        &f.store,
    )
    .unwrap();
    let workers = Workers::new();
    let activity = workers.get("outbox");
    let effects = super::credential_effects(f.issuer.clone(), grants, false, reauthorization);
    assert_eq!(effects.settlement, CredentialSettlement::DirectRevocation);
    assert_eq!(effects.reauthorization_recovery, reauthorization);
    assert!(effects.exact_keys.is_none());
    let mut worker = Some(super::dependencies(
        &f.store,
        dispatch.clone(),
        membership.outbox_wake(),
        activity.clone(),
        super::OutboxEffects {
            adapter: Arc::new(NativeHomes::new(&f.base)),
            credentials: Some(effects),
            channels: None,
        },
    ));
    let wake = membership
        .post_commit_wake(None, dispatch, local.into())
        .unwrap();
    let mut shutdown = ShutdownCoordinator::new();
    membership.register(&mut shutdown);
    ControlPlaneComposition::register_outbox_worker(
        &mut worker,
        &mut shutdown,
        OutboxWorker::spawn,
    );
    wake.committed(&f.receipt.sandbox_id, WorkKind::Outbox);
    Running { shutdown, activity }
}

fn physical_revokes(ledger: &KeyOnlyIssuer) -> usize {
    let deletes = ledger.deletes.lock().unwrap();
    assert!(deletes.iter().all(|(id, _)| id == ISSUED), "{deletes:?}");
    deletes.iter().filter(|(_, status)| *status == 204).count()
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn direct_revocation_replays_404_and_publishes_retired() {
    let f = sealed("sbx_se7_direct_revocation").await;
    f.ledger.lose_confirmation.store(true, Ordering::SeqCst);
    let running = start(&f, Arc::new(Grants), true);
    let settled = await_rows(
        &f.rows(),
        std::slice::from_ref(&f.credential.debt_key),
        "settled",
    )
    .await;
    running.stop().await;

    // The first attempt deleted the issued key, then lost its confirmation.
    // The replay answered 404 for the same key and proved its absence.
    assert_eq!(f.ledger.lost_listings.load(Ordering::SeqCst), 1);
    assert_eq!(
        *f.ledger.deletes.lock().unwrap(),
        vec![(ISSUED.to_owned(), 204), (ISSUED.to_owned(), 404)]
    );
    let row = &settled[0];
    assert!(row
        .get_document("settlement")
        .unwrap()
        .get_str("evidence_id")
        .is_ok());
    assert!(row.get("claim").is_none());
    f.assert_retired().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn disabled_reauthorization_holds_a_parked_debt_until_operator_resume() {
    let f = sealed("sbx_se7_reauthorization_hold").await;
    let owner = Arc::new(Callback::default());
    let parked =
        |row: &Document| row.get_str("last_error").ok() == Some("reauthorization_required");

    // With recovery enabled, the missing owner grant parks the debt.
    let running = start(&f, owner.clone(), true);
    f.await_debt(parked).await;
    running.stop().await;
    let parked = f.debt().await;
    assert_eq!(parked.get_str("status").unwrap(), "pending");
    assert!(parked.get("hold").is_none() && parked.get("claim").is_none());
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);

    // Recovery is disabled, then the owner's callback supplies a new grant.
    owner.granted.store(true, Ordering::SeqCst);
    let asked = owner.asked.load(Ordering::SeqCst);
    let running = start(&f, owner.clone(), false);
    let held = f.await_debt(|row| row.get("hold").is_some()).await;
    // Later sweeps neither claim it nor send anything.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(
        f.debt().await,
        held,
        "no revision churn after the hold commits"
    );
    let shard = sandbox_shard_id(f.receipt.sandbox_id.as_str());
    let now = DateTime::now().timestamp_millis();
    let due = f
        .store
        .outbox_debts()
        .due_in(&[shard], now, 8)
        .await
        .unwrap();
    assert!(due
        .iter()
        .all(|debt| debt.debt_key != f.credential.debt_key));
    running.stop().await;
    assert_eq!(
        f.ledger.requests.load(Ordering::SeqCst),
        0,
        "no issuer call"
    );
    assert_eq!(
        owner.asked.load(Ordering::SeqCst),
        asked,
        "no grant resolution"
    );
    let hold = held.get_document("hold").unwrap();
    assert_eq!(hold.get_str("reason").unwrap(), "reauthorization_required");
    assert_eq!(held.get_str("status").unwrap(), "pending");
    assert_eq!(
        held.get_str("last_error").unwrap(),
        "reauthorization_required"
    );
    assert!(held.get("claim").is_none());
    for field in [
        "payload",
        "op_id",
        "op_fence",
        "owner_id",
        "sandbox_id",
        "next_attempt_at_ms",
    ] {
        assert_eq!(held.get(field), parked.get(field), "{field}");
    }
    let revision = held.get_i64("claim_revision").unwrap();
    assert_eq!(revision, parked.get_i64("claim_revision").unwrap() + 1);
    assert_eq!(f.publish().await, RetirementPublication::Pending);
    assert_eq!(
        f.custody_rows().await,
        1,
        "a held debt keeps its local custody"
    );

    // Only an explicit resume under the exact claim revision reopens it.
    let outbox = f.store.outbox_debts();
    let operator = SubjectId::new("fixture-operator");
    let key = &f.credential.debt_key;
    let stale = u64::try_from(revision - 1).unwrap();
    let exact = u64::try_from(revision).unwrap();
    assert_eq!(
        outbox
            .resume_held(key, stale, &operator, now)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    assert_eq!(
        outbox
            .resume_held(key, exact, &operator, now)
            .await
            .unwrap(),
        WriteDisposition::Applied(OutboxStatus::Pending)
    );
    assert_eq!(
        outbox
            .resume_held(key, exact, &operator, now)
            .await
            .unwrap(),
        WriteDisposition::Superseded
    );
    let resumed = f.debt().await;
    assert!(resumed.get("hold").is_none() && resumed.get("last_error").is_none());
    let release = resumed.get_document("hold_release").unwrap();
    assert_eq!(release.get_str("by").unwrap(), "fixture-operator");
    for field in ["payload", "op_id", "op_fence", "attempts", "claim_revision"] {
        assert_eq!(resumed.get(field), held.get(field), "{field}");
    }

    // Recovery stays disabled. The resumed debt revokes once with the owner's
    // current grant as an ordinary attempt.
    let running = start(&f, owner.clone(), false);
    let settled = await_rows(&f.rows(), std::slice::from_ref(key), "settled").await;
    running.stop().await;
    assert_eq!(physical_revokes(&f.ledger), 1);
    assert_eq!(f.ledger.lost_listings.load(Ordering::SeqCst), 0);
    assert!(settled[0].get("hold").is_none());
    f.assert_retired().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn enabled_reauthorization_recovers_a_parked_debt_after_the_owner_callback() {
    let f = sealed("sbx_se7_reauthorization_recovery").await;
    let owner = Arc::new(Callback::default());
    let running = start(&f, owner.clone(), true);
    f.await_debt(|row| row.get_str("last_error").ok() == Some("reauthorization_required"))
        .await;
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);
    owner.granted.store(true, Ordering::SeqCst);
    let settled = await_rows(
        &f.rows(),
        std::slice::from_ref(&f.credential.debt_key),
        "settled",
    )
    .await;
    running.stop().await;
    assert!(settled[0].get("hold").is_none() && settled[0].get("hold_release").is_none());
    assert_eq!(physical_revokes(&f.ledger), 1);
    f.assert_retired().await;
}

async fn settle_as_client(mut f: Sealed, withdrawn: bool) {
    let owner = Arc::new(Callback::default());
    if withdrawn {
        f.ledger.keys.lock().unwrap().remove(ISSUED);
    }
    // Capture the existing retryable result before the application is available.
    let worker = start(&f, owner.clone(), true);
    f.await_debt(|row| row.get_str("last_error").ok() == Some("reauthorization_required"))
        .await;
    worker.stop().await;
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);
    f.issuer = Arc::new(
        KeyIssuer::new(reqwest::Client::new(), &f.base, "fixture")
            .with_client_retirement("client", "fixture"),
    );
    let worker = start(&f, owner.clone(), !withdrawn);
    let settled = await_rows(
        &f.rows(),
        std::slice::from_ref(&f.credential.debt_key),
        "settled",
    )
    .await;
    worker.stop().await;
    assert!(!owner.granted.load(Ordering::SeqCst));
    assert!(settled[0].get("claim").is_none());
    assert_eq!(
        *f.ledger.deletes.lock().unwrap(),
        vec![(ISSUED.to_owned(), 200)]
    );
    f.assert_retired().await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn parked_live_app_key_retires_without_an_owner_session() {
    settle_as_client(sealed("sbx_client_retirement").await, false).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn parked_key_ended_by_withdrawal_settles_with_the_same_client_answer() {
    settle_as_client(sealed("sbx_withdrawn_retirement").await, true).await;
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
async fn sealed_debt_waits_between_renewals_on_unreadable_access_and_on_claim_loss() {
    use crate::outbox::credential::{deliver_with_schedule, CredentialFailure};
    use crate::store::outbox_debts::AttemptError;
    let f = sealed("sbx_handover").await;
    let owner = crate::sandbox::BetweenRenewals::new(&f.credential.owner_id).await;
    let issuer = Arc::new(
        KeyIssuer::new(reqwest::Client::new(), &f.base, "fixture")
            .with_client_retirement("client", "fixture"),
    );
    let DebtPayload::Credentials(targets) = &f.credential.payload else {
        unreachable!()
    };
    let store = f.store.outbox_debts();
    let effects = super::credential_effects(issuer.clone(), owner.clone(), false, false);
    for unreadable in [false, true] {
        owner.store.set_unavailable(unreadable);
        let result = deliver_with_schedule(
            Some(&effects),
            &store,
            &f.credential,
            targets,
            &|| true,
            Default::default(),
        )
        .await;
        assert!(matches!(
            result,
            Err(CredentialFailure::Retry(AttemptError::Unavailable))
        ));
    }
    assert_eq!(owner.observed.load(Ordering::SeqCst), 2);
    let effects = super::credential_effects(issuer, Arc::new(Callback::default()), false, false);
    let checks = AtomicUsize::new(0);
    let result = deliver_with_schedule(
        Some(&effects),
        &store,
        &f.credential,
        targets,
        &|| checks.fetch_add(1, Ordering::SeqCst) < 2,
        Default::default(),
    )
    .await;
    assert!(matches!(result, Err(CredentialFailure::CustodyLost)));
    assert_eq!(f.ledger.requests.load(Ordering::SeqCst), 0);
    assert!(f.ledger.deletes.lock().unwrap().is_empty());
    f.server.abort();
    f.database.drop().await.unwrap();
}
