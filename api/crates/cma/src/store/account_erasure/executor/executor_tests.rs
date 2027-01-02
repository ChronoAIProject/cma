//! Native MongoDB 8 evidence for the production account erasure worker.
use super::providers::{IssuedKey, Retained};
use super::*;
use crate::store::account_deletions::{MongoAccountDeletionStore, DRAIN_EVIDENCE, PROGRESS};
use crate::store::account_erasure::tests::{database, put, sandbox};
use crate::store::account_erasure::{catalog, qualification_record::QUALIFICATIONS};
use layer2_core::account_deletion::{
    AccountDeletionId, AccountDeletionStatus, AccountDeletionStore, AccountErasureWorker,
    ErasureTick,
};
use mongodb::bson::{doc, Document};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use tracing::Instrument as _;
use tracing_subscriber::layer::SubscriberExt as _;

const OWNER: &str = "erased-owner";
const OTHER: &str = "kept-owner";
const DEPLOYMENT: &str = "fixture-deployment";

/// The owner's NyxID inventory as the issuer would list it.
#[derive(Default)]
struct Provider {
    issued: Mutex<Vec<IssuedKey>>,
    active: Mutex<BTreeSet<String>>,
    down: AtomicBool,
    return_attempts: AtomicUsize,
    retry_return: AtomicBool,
    reads: AtomicUsize,
    revoked: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl ManagedKeyAuthority for Provider {
    async fn return_access_for_erasure(&self, _: &SubjectId) -> Result<(), String> {
        self.return_attempts.fetch_add(1, Ordering::SeqCst);
        if self.retry_return.swap(false, Ordering::SeqCst) {
            return Err("local read failed".into());
        }
        Ok(())
    }
    async fn issued_keys(
        &self,
        _: &SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
    ) -> Result<Vec<IssuedKey>, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        if self.down.load(Ordering::SeqCst) {
            return Err("listing unavailable".into());
        }
        Ok(self.issued.lock().unwrap().clone())
    }
    async fn key_active(
        &self,
        _: &SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
        id: &str,
    ) -> Result<bool, String> {
        if self.down.load(Ordering::SeqCst) {
            return Err("listing unavailable".into());
        }
        Ok(self.active.lock().unwrap().contains(id))
    }
    async fn revoke(
        &self,
        _: &SubjectId,
        _: Option<&layer2_core::sandbox::Sandbox>,
        id: &str,
    ) -> Result<(), String> {
        if self.down.load(Ordering::SeqCst) {
            return Err("issuer unavailable".into());
        }
        self.revoked.lock().unwrap().push(id.to_owned());
        self.active.lock().unwrap().remove(id);
        self.issued.lock().unwrap().retain(|key| key.id != id);
        Ok(())
    }
}

/// A runtime provider whose live Sandbox runtimes and Homes the test controls.
#[derive(Default)]
pub(crate) struct Runtime {
    pub(crate) live: Mutex<BTreeSet<String>>,
    pub(crate) homes: Homes,
    /// Native Claims, Sandboxes, Pods and PVCs the census reports.
    pub(crate) native: Mutex<Vec<String>>,
    pub(crate) native_down: AtomicBool,
}

/// A complete Home inventory the test controls; a listed Home's exact
/// allocation is present, any other is absent.
#[derive(Default)]
pub(crate) struct Homes {
    pub(crate) live: Mutex<Vec<layer3_adapter::HomeVolumeAttachment>>,
}

#[async_trait::async_trait]
impl layer3_adapter::HomeVolumeStore for Homes {
    async fn inventory(&self) -> layer3_adapter::Result<Vec<layer3_adapter::HomeVolumeAttachment>> {
        Ok(self.live.lock().unwrap().clone())
    }
    async fn confirm_allocation_absent(
        &self,
        home: &layer3_adapter::HomeVolumeAttachment,
    ) -> layer3_adapter::Result<()> {
        if self
            .live
            .lock()
            .unwrap()
            .iter()
            .any(|live| live.request.volume_id == home.request.volume_id)
        {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "native allocation still present".into(),
            ));
        }
        Ok(())
    }
    async fn prepare(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
    ) -> layer3_adapter::Result<layer3_adapter::HomeVolumeReceipt> {
        panic!("erasure never prepares a Home")
    }
    async fn verify(&self, _: &layer3_adapter::HomeVolumeAttachment) -> layer3_adapter::Result<()> {
        panic!("erasure never verifies a Home")
    }
    async fn remove(
        &self,
        _: &layer3_adapter::HomeVolumeRequest,
        _: Option<&layer3_adapter::HomeVolumeReceipt>,
    ) -> layer3_adapter::Result<()> {
        panic!("erasure never removes a Home")
    }
}

#[async_trait::async_trait]
impl SandboxAdapter for Runtime {
    fn capabilities(&self) -> layer3_adapter::AdapterCapabilities {
        panic!("erasure never reads runtime capabilities")
    }
    async fn provision(
        &self,
        _: &layer3_adapter::SandboxSpec,
    ) -> layer3_adapter::Result<layer3_adapter::RuntimeHandle> {
        panic!("erasure never provisions")
    }
    async fn reconnect_agent(
        &self,
        _: &layer3_adapter::RuntimeHandle,
        _: u64,
        _: &layer3_adapter::AgentOpenRequest,
        _retained_settings: layer3_adapter::RetainedAgentSettings,
        _: &str,
        _: tokio::sync::mpsc::Sender<layer3_adapter::ConversationUpdate>,
    ) -> layer3_adapter::Result<layer3_adapter::ConversationChannel> {
        panic!("erasure never reconnects an Agent")
    }
    async fn resources(
        &self,
        _: &layer3_adapter::RuntimeHandle,
    ) -> layer3_adapter::Result<layer3_adapter::ResourceReading> {
        panic!("erasure never reads resources")
    }
    async fn teardown(&self, _: &layer3_adapter::RuntimeHandle) -> layer3_adapter::Result<()> {
        panic!("erasure never tears down a handle")
    }
    async fn runtime_exists_for_sandbox(&self, id: &str) -> layer3_adapter::Result<bool> {
        Ok(self.live.lock().unwrap().contains(id))
    }
    async fn runtime_inventory(
        &self,
    ) -> layer3_adapter::Result<Vec<layer3_adapter::RuntimeObservation>> {
        Ok(Vec::new())
    }
    fn home_volumes(&self) -> Option<&dyn layer3_adapter::HomeVolumeStore> {
        Some(&self.homes)
    }
    async fn native_sandbox_census(
        &self,
        _: &BTreeSet<String>,
    ) -> layer3_adapter::Result<Vec<String>> {
        if self.native_down.load(Ordering::SeqCst) {
            return Err(layer3_adapter::AdapterError::Unavailable(
                "native census unavailable".into(),
            ));
        }
        Ok(self.native.lock().unwrap().clone())
    }
}

/// Every event's target, rootness and rendered `message field=value...` line.
#[derive(Clone, Default)]
pub(crate) struct Lines(Arc<Mutex<Vec<(String, bool, String)>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Lines {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        #[derive(Default)]
        struct Render(String, String);
        impl tracing::field::Visit for Render {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                } else {
                    self.1.push_str(&format!(" {}={value:?}", field.name()));
                }
            }
        }
        let mut render = Render::default();
        event.record(&mut render);
        self.0.lock().unwrap().push((
            event.metadata().target().to_owned(),
            event.is_root(),
            format!("{}{}", render.0, render.1),
        ));
    }
}

impl Lines {
    pub(crate) fn drain_lines(&self) -> Vec<(String, bool, String)> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, _, line)| line.starts_with("account_erasure_transaction_drain_committed"))
            .cloned()
            .collect()
    }
}

fn options() -> Options<'static> {
    // The configuration defaults `Options::from_config` reads in production.
    Options {
        billing_enabled: false,
        allocation_rollups_enabled: Some(false),
        agent_shared_observation: Some(false),
        retain_legal_consents: false,
        sandbox_claims: false,
        sandbox_claim_operations: None,
        transaction_drain_minimum_secs: 120,
        drain_qualification: None,
    }
}

async fn executor(
    db: &Database,
    provider: Arc<Provider>,
    runtime: Arc<Runtime>,
) -> ErasureExecutor {
    let sandboxes = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    ErasureExecutor::new(
        db.clone(),
        Arc::new(sandboxes),
        runtime,
        provider,
        options(),
        DEPLOYMENT.into(),
    )
}

const MINT: &str = "mint_00000000-0000-4000-8000-000000000001";

/// A Mint intent exactly as the production issuance writer stores it: the
/// validated record nested under `record`, with no returned key ID.
fn issuance(sandbox: &str, owner: &str, operation: &str) -> Document {
    use crate::sandbox::{CredentialIssuance, IssuanceIdentity, IssuanceState};
    let at = layer2_core::now_rfc3339();
    let intent = CredentialIssuance {
        operation_id: operation.into(),
        sandbox_id: layer2_core::SandboxId(sandbox.into()),
        owner: SubjectId::new(owner),
        generation: 1,
        identity: IssuanceIdentity::Prepared {
            provider_identity: "a".repeat(64),
            request_digest: "b".repeat(64),
        },
        owner_authority: None,
        original_holder: "fixture-holder".into(),
        original_fence: 1,
        created_at: at.clone(),
        next_check_at: at,
        state: IssuanceState::Unknown,
    };
    doc! {
        "_id": sandbox, "document_schema_version": 1_i64,
        "record": mongodb::bson::serialize_to_document(&intent).unwrap(),
    }
}

/// The operator's qualification record for `deployment` on this database.
async fn qualify(db: &Database, deployment: &str) {
    put(
        db,
        QUALIFICATIONS,
        doc! {
            "_id": "current", "evidence_sha256": "a".repeat(64),
            "deployment_id": deployment, "database": db.name(),
            "writer_cohort": format!("{deployment}/{}", db.name()),
            "qualified_lifetime_secs": 60_i64, "finality_secs": 120_i64,
        },
    )
    .await;
}

/// One erased owner and one preserved owner, each with a Sandbox, an Agent and a log row.
async fn seed(db: &Database) {
    for (owner, suffix) in [(OWNER, "owned"), (OTHER, "other")] {
        let sandbox_id = format!("sbx_{suffix}");
        sandbox(db, owner, &sandbox_id).await;
        put(
            db,
            "agents",
            doc! {"_id": format!("agt_{suffix}"), "sandbox_id": &sandbox_id, "owner": owner, "creation_key": suffix},
        )
        .await;
        put(
            db,
            "agent_log",
            doc! {"_id": format!("log_{suffix}"), "agent_id": format!("agt_{suffix}")},
        )
        .await;
    }
}

pub(super) async fn present(db: &Database, collection: &str, id: &str) -> bool {
    db.collection::<Document>(collection)
        .find_one(doc! {"_id": id})
        .await
        .unwrap()
        .is_some()
}

pub(super) async fn receipt(store: &MongoAccountDeletionStore, key: &str) -> AccountDeletionId {
    store
        .request(&SubjectId::new(OWNER), key, &layer2_core::now_rfc3339())
        .await
        .unwrap()
        .id
}

/// One request to the public account deletion route as the verified owner.
async fn http(
    router: &axum::Router,
    method: &str,
    body: Option<serde_json::Value>,
) -> (u16, serde_json::Value) {
    use tower::ServiceExt as _;
    let mut request = axum::http::Request::builder()
        .method(method)
        .uri("/api/v1/account/deletion")
        .header("Idempotency-Key", "end-to-end");
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let mut request = request
        .body(body.map_or_else(axum::body::Body::empty, |value| {
            axum::body::Body::from(value.to_string())
        }))
        .unwrap();
    let owner = SubjectId::new(OWNER);
    request
        .extensions_mut()
        .insert(layer1_public::AuthenticatedSubject(owner.clone()));
    request
        .extensions_mut()
        .insert(layer2_core::Authorization::new([
            layer2_core::Capability::UseOwnSandboxes,
        ]));
    request
        .extensions_mut()
        .insert(layer2_core::account_deletion::OwnerSessionAuthority::verified_personal(owner));
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 65_536)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/// Tick the worker until `done` holds for the receipt, within `budget`.
async fn drive(
    worker: &AccountErasureWorker,
    store: &MongoAccountDeletionStore,
    id: &AccountDeletionId,
    budget: Duration,
    done: impl Fn(&AccountDeletion) -> bool,
) -> AccountDeletion {
    let deadline = Instant::now() + budget;
    let (mut revision, mut changed) = (0, Instant::now());
    loop {
        let current = store.get(id).await.unwrap().unwrap();
        if done(&current) {
            return current;
        }
        // A working receipt commits progress at least every polling interval.
        if current.revision != revision {
            (revision, changed) = (current.revision, Instant::now());
        }
        assert!(
            changed.elapsed() < Duration::from_secs(30),
            "receipt made no progress: {:?} {:?} {:?}",
            current.status,
            current.step,
            current.block
        );
        assert!(
            Instant::now() < deadline,
            "receipt stalled: {:?} {:?} {:?}",
            current.status,
            current.step,
            current.block
        );
        if matches!(worker.tick().await.unwrap(), ErasureTick::Idle) {
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
}

fn worker(
    store: &MongoAccountDeletionStore,
    executor: ErasureExecutor,
    holder: &str,
) -> AccountErasureWorker {
    AccountErasureWorker::new(
        Arc::new(store.clone()),
        Arc::new(executor),
        holder,
        Duration::from_secs(30),
        Duration::from_secs(3600),
    )
}

pub(super) fn migrated_debt(
    kind: &str,
    payload: Document,
    sandbox_id: &str,
    owner: &str,
) -> Document {
    use cma_service_migrations::atomic_lifecycle::{debt_key, sandbox_shard_id};
    let key = debt_key(sandbox_id, kind, 1);
    doc! {
        "_id": &key, "debt_key": &key, "sandbox_id": sandbox_id, "owner_id": owner,
        "kind": kind, "op_fence": 1_i64, "payload": payload, "status": "pending",
        "attempts": 0, "next_attempt_at_ms": 1_i64, "created_at_ms": 1_i64,
        "shard_id": i32::from(sandbox_shard_id(sandbox_id)),
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_unobserved_migrated_mint_holds_credential_erasure() {
    use cma_service_migrations::atomic_lifecycle::OUTBOX_DEBTS;

    let db = database().await;
    let sandbox_id = "sbx_unobserved";
    sandbox(&db, OWNER, sandbox_id).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let deletion = at_step(&db, &store, "revoke_credentials").await;
    let provider = Arc::new(Provider::default());
    provider.issued.lock().unwrap().push(IssuedKey {
        id: "unattributed-key".into(),
        operation: "unattributed-mint".into(),
    });
    provider
        .active
        .lock()
        .unwrap()
        .insert("unattributed-key".into());
    let erasure = executor(&db, provider.clone(), Arc::default()).await;
    let run = || erasure.run(&deletion, ErasureStep::RevokeCredentials);

    assert!(matches!(
        run().await.unwrap(),
        StepOutcome::Inventoried { .. }
    ));
    let debt = migrated_debt(
        "credential_revoke",
        doc! {"legacy_unobserved": true},
        sandbox_id,
        OWNER,
    );
    put(&db, OUTBOX_DEBTS, debt.clone()).await;
    assert!(matches!(
        run().await.unwrap(),
        StepOutcome::Progressed { .. }
    ));
    assert!(present(&db, OUTBOX_DEBTS, debt.get_str("_id").unwrap()).await);
    assert!(provider.revoked.lock().unwrap().is_empty());
    db.drop().await.unwrap();
}

#[tokio::test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_local_read_failure_keeps_the_selected_subject_for_the_next_erasure_page() {
    use crate::store::{account_erasure::{records::erase_with_provider, Cursor, TransactionDrainQualification}, auth::SUBJECTS};
    let db = database().await;
    put(&db, SUBJECTS, doc! { "_id": OWNER }).await;
    let owner = SubjectId::new(OWNER);
    let inventory = ErasureInventory::default();
    let provider = Provider::default();
    provider.retry_return.store(true, Ordering::SeqCst);
    let mut cursor = Cursor::default();
    cursor.test_drain_seconds = Some(0);
    let mut options = options();
    options.drain_qualification = Some(TransactionDrainQualification::fixture());
    let mut retried = false;
    for _ in 0..1000 {
        let result = erase_with_provider(Some(&provider), &db, &[target(&owner, &inventory)], &mut cursor,
            &layer2_core::now_rfc3339(), options).await;
        match result {
            Err(Error::Store(reason)) if reason == "local read failed" => {
                assert!(present(&db, SUBJECTS, OWNER).await);
                assert!(!retried);
                retried = true;
            }
            other => {
                if !other.unwrap().has_more {
                    break;
                }
            }
        }
    }
    assert!(retried);
    assert_eq!(provider.return_attempts.load(Ordering::SeqCst), 2);
    assert!(!present(&db, SUBJECTS, OWNER).await);
    db.drop().await.unwrap();
}

include!("executor_tests/worker_and_authority.rs");
include!("executor_tests/pre_purge_and_publication.rs");
include!("executor_tests/restart_and_residue.rs");
include!("executor_tests/interrupted_pages.rs");

#[path = "executor_tests/prepared_claim.rs"]
mod prepared_claim;
