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
    reads: AtomicUsize,
    revoked: Mutex<Vec<String>>,
}

#[async_trait::async_trait]
impl ManagedKeyAuthority for Provider {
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

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_running_receipt_completes_after_a_real_drain_with_one_evidence_line() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    seed(&db).await;
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    // The public route admits the receipt; the same key replays it.
    let router = layer1_public::rest::account_deletion_router(Arc::new(
        layer2_core::account_deletion::AccountDeletionService::new(
            Arc::new(store.clone()),
            Arc::new(layer2_core::account_deletion::AvailableAccounts),
            true,
        ),
    ));
    let posted = Instant::now();
    let acknowledge = serde_json::json!({"acknowledge": "irreversible"});
    let (status, admitted) = http(&router, "POST", Some(acknowledge.clone())).await;
    assert_eq!(status, 202, "{admitted}");
    let id = AccountDeletionId(admitted["id"].as_str().unwrap().to_owned());
    let (status, replayed) = http(&router, "POST", Some(acknowledge)).await;
    assert_eq!(status, 202, "{replayed}");
    assert_eq!(replayed["id"], admitted["id"]);
    let provider = Arc::new(Provider::default());
    let erasure = worker(
        &store,
        executor(&db, provider.clone(), Arc::default())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    // The worker runs inside a span; the evidence line must still be a root.
    let completed = drive(&erasure, &store, &id, Duration::from_secs(420), |receipt| {
        receipt.status != AccountDeletionStatus::Running
    })
    .instrument(tracing::info_span!("erasure_worker_tick"))
    .await;
    assert_eq!(
        completed.status,
        AccountDeletionStatus::Completed,
        "{:?}",
        completed.block
    );
    let completed_at = completed.completed_at.clone().unwrap();
    // The first terminal GET for the same receipt, within 180 s of the 202.
    let (status, terminal) = http(&router, "GET", None).await;
    assert_eq!(status, 200, "{terminal}");
    assert_eq!(terminal["id"], admitted["id"]);
    assert_eq!(terminal["status"], "completed");
    assert_eq!(terminal["completed_at"], completed_at.as_str());
    let steps: Vec<ErasureStep> = serde_json::from_value(serde_json::Value::Array(
        terminal["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| step["step"].clone())
            .collect(),
    ))
    .unwrap();
    assert_eq!(steps, layer2_core::account_deletion::ERASURE_ORDER.to_vec());
    assert!(
        posted.elapsed() < Duration::from_secs(180),
        "{:?}",
        posted.elapsed()
    );
    // Every catalog collection was checked and none holds an owner row.
    let residue = completed.residue.clone().unwrap();
    let names: BTreeSet<_> = catalog::ERASURE
        .iter()
        .map(|entry| entry.collection.to_owned())
        .collect();
    assert!(names.len() >= 148);
    assert_eq!(
        residue.records.keys().cloned().collect::<BTreeSet<_>>(),
        names
    );
    assert!(residue.records.values().all(|count| *count == 0));
    assert_eq!(residue.keys.remaining, 0);
    let empty_at = residue.keys.empty_at.clone().unwrap();
    assert!(
        empty_at < completed_at,
        "{empty_at} must precede {completed_at}"
    );
    // The provider was read although no key ID was ever known.
    assert!(provider.reads.load(Ordering::SeqCst) > 0);
    // The owner's records are erased and the other owner's are kept.
    for (collection, id) in [
        ("sandboxes", "sbx_owned"),
        ("agents", "agt_owned"),
        ("agent_log", "log_owned"),
    ] {
        assert!(!present(&db, collection, id).await, "{collection}/{id}");
    }
    for (collection, id) in [
        ("sandboxes", "sbx_other"),
        ("agents", "agt_other"),
        ("agent_log", "log_other"),
    ] {
        assert!(present(&db, collection, id).await, "{collection}/{id}");
    }
    // The identity-bearing progress row went with the completing transaction.
    assert!(!present(&db, PROGRESS, id.as_str()).await);
    let evidence = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find_one(doc! {"_id": id.as_str()})
        .await
        .unwrap()
        .unwrap();
    assert!(evidence.get_bool("published").unwrap());
    assert_eq!(evidence.get_str("committed_at").unwrap(), completed_at);
    // Exactly one root line, in the checker's field order, after the commit.
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1, "{published:?}");
    let (target, root, line) = published[0].clone();
    assert_eq!(target, "account_erasure");
    assert!(root, "the evidence line must not inherit the worker span");
    let field = |name: &str| -> String {
        line.split(' ')
            .find_map(|part| part.strip_prefix(&format!("{name}=")))
            .unwrap()
            .to_owned()
    };
    let millis = |name: &str| field(name).parse::<i64>().unwrap();
    let scope = serde_json::to_string(&["sbx_owned"]).unwrap();
    use sha2::Digest as _;
    let digest = format!("{:x}", sha2::Sha256::digest(scope.as_bytes()));
    let expected = format!(
        "account_erasure_transaction_drain_committed receipt_id={} sandbox_ids_sha256={digest} started_at_ms={} deadline_at_ms={} deadline_reached_at_ms={} qualified_minimum_ms={} fence_recheck_new_rows=0 committed_at={completed_at}",
        id.as_str(),
        millis("started_at_ms"),
        millis("deadline_at_ms"),
        millis("deadline_reached_at_ms"),
        millis("qualified_minimum_ms"),
    );
    assert_eq!(line, expected);
    assert!(millis("qualified_minimum_ms") >= 120_000);
    assert_eq!(
        millis("deadline_at_ms") - millis("started_at_ms"),
        millis("qualified_minimum_ms")
    );
    assert!(millis("deadline_reached_at_ms") >= millis("deadline_at_ms"));
    // Review evidence (visible with --nocapture): the committed line and stamps.
    println!("evidence-line target={target} root={root} {line}");
    println!(
        "evidence-receipt completed_at={completed_at} empty_at={empty_at} catalog_names={}",
        residue.records.len()
    );
    // A published row is never printed again; a lost claim replays the identical line.
    publish_unpublished(&db).await;
    assert_eq!(lines.drain_lines().len(), 1);
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"published": false, "claim": null}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    let replayed = lines.drain_lines();
    assert_eq!(replayed.len(), 2);
    assert_eq!(replayed[1], replayed[0]);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_absent_or_foreign_qualification_blocks_before_any_record_is_erased() {
    for deployment in [None, Some("another-deployment")] {
        let db = database().await;
        seed(&db).await;
        if let Some(deployment) = deployment {
            qualify(&db, deployment).await;
        }
        let store = MongoAccountDeletionStore::open(&db).await.unwrap();
        let id = receipt(&store, "unqualified").await;
        let erasure = worker(
            &store,
            executor(&db, Arc::default(), Arc::default()).await,
            "replica-a",
        );
        let blocked = drive(&erasure, &store, &id, Duration::from_secs(60), |receipt| {
            receipt.status != AccountDeletionStatus::Running
        })
        .await;
        assert_eq!(blocked.status, AccountDeletionStatus::Blocked);
        assert_eq!(blocked.step, ErasureStep::EraseRecords);
        assert_eq!(
            blocked.block,
            Some(ErasureBlock::CohortInterventionRequired {
                reason: "transaction_drain_qualification_required".into()
            })
        );
        for (collection, row) in [
            ("sandboxes", "sbx_owned"),
            ("agents", "agt_owned"),
            ("agent_log", "log_owned"),
        ] {
            assert!(present(&db, collection, row).await, "{collection}/{row}");
        }
        db.drop().await.unwrap();
    }
}

/// Selected by `store::isolation::tests::real_erasure_lifetime_denial_blocks_instead_of_reading_as_absent`
/// on the authenticated replica set, where a denied read is a real code-13 refusal.
pub(crate) async fn verify_lifetime_denial() {
    let uri = std::env::var("CMA_AUTHENTICATED_TEST_MONGODB_URI").unwrap();
    let db = mongodb::Client::with_uri_str(&uri)
        .await
        .unwrap()
        .database(&format!(
            "erasure_lifetime_{}",
            uuid::Uuid::new_v4().simple()
        ));
    qualify(&db, DEPLOYMENT).await;
    let password = uuid::Uuid::new_v4().simple().to_string();
    db.run_command(doc! {
        "createUser": "least-privilege", "pwd": &password,
        "roles": [{"role": "readWrite", "db": db.name()}],
    })
    .await
    .unwrap();
    let mut client = mongodb::options::ClientOptions::parse(&uri).await.unwrap();
    client.credential = Some(
        mongodb::options::Credential::builder()
            .username("least-privilege".to_owned())
            .password(password)
            .source(db.name().to_owned())
            .build(),
    );
    let limited = mongodb::Client::with_options(client)
        .unwrap()
        .database(db.name());
    // The same record is readable to the limited credential; only the live read fails.
    assert!(present(&limited, QUALIFICATIONS, "current").await);
    let failure = records::qualify(&executor(&limited, Arc::default(), Arc::default()).await)
        .await
        .unwrap_err();
    assert_eq!(
        failure,
        ErasureFailure::Blocked {
            reason: ErasureBlock::CohortInterventionRequired {
                reason: "transaction_lifetime_unobservable".into()
            }
        }
    );
    // The full credential reads the live lifetime and is qualified.
    let (_, identity) = records::qualify(&executor(&db, Arc::default(), Arc::default()).await)
        .await
        .unwrap();
    assert_eq!(identity.record.unwrap().evidence_sha256, "a".repeat(64));
    assert_eq!(identity.effective_bound_secs, 120);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_mint_without_a_returned_key_id_is_never_proved_absent_by_known_ids() {
    let db = database().await;
    seed(&db).await;
    let provider = Arc::new(Provider::default());
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, provider.clone(), runtime.clone()).await;
    use layer2_core::sandbox::store::SandboxStore as _;
    let read = || async {
        let sandbox = erasure
            .sandboxes
            .get_sandbox(&layer2_core::SandboxId("sbx_owned".into()))
            .await
            .unwrap()
            .unwrap();
        homes::sandbox_released(
            &erasure,
            &SubjectId::new(OWNER),
            &sandbox,
            &Retained::default(),
        )
        .await
    };
    // No retained identity and an empty inventory: absence is read, not assumed.
    assert_eq!(read().await, Ok(true));
    let reads = provider.reads.load(Ordering::SeqCst);
    assert!(reads > 0);
    // A production-written Mint that never returned its key ID matches the
    // owner's complete inventory by its nested operation, with no known key ID.
    put(
        &db,
        "sandbox_credential_issuance",
        issuance("sbx_owned", OWNER, MINT),
    )
    .await;
    assert_eq!(
        read().await,
        Ok(true),
        "a clean canonical Mint clears the gate"
    );
    provider.issued.lock().unwrap().push(IssuedKey {
        id: "key-from-mint".into(),
        operation: MINT.into(),
    });
    assert_eq!(read().await, Ok(false));
    provider.issued.lock().unwrap().clear();
    assert_eq!(read().await, Ok(true));
    // A record for another owner or Sandbox is not this Sandbox's proof.
    for (sandbox, owner) in [("sbx_owned", OTHER), ("sbx_other", OWNER)] {
        let mut foreign = issuance(sandbox, owner, MINT);
        foreign.insert("_id", "sbx_owned");
        db.collection::<Document>("sandbox_credential_issuance")
            .replace_one(doc! {"_id": "sbx_owned"}, foreign)
            .await
            .unwrap();
        assert_eq!(read().await, Ok(false), "{sandbox}/{owner}");
    }
    db.collection::<Document>("sandbox_credential_issuance")
        .replace_one(
            doc! {"_id": "sbx_owned"},
            issuance("sbx_owned", OWNER, MINT),
        )
        .await
        .unwrap();
    // A corrupt record is missing proof, never an empty one.
    db.collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$unset": {"record.operation_id": ""}},
        )
        .await
        .unwrap();
    assert_eq!(read().await, Ok(false));
    db.collection::<Document>("sandbox_credential_issuance")
        .replace_one(
            doc! {"_id": "sbx_owned"},
            issuance("sbx_owned", OWNER, MINT),
        )
        .await
        .unwrap();
    assert_eq!(read().await, Ok(true));
    // A previously observed exact key ID is checked against the raw inventory.
    db.collection::<Document>("sandbox_credential_issuance")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$set": {"late_provider_key_id": "late-key"}},
        )
        .await
        .unwrap();
    provider.active.lock().unwrap().insert("late-key".into());
    assert_eq!(read().await, Ok(false));
    provider.active.lock().unwrap().clear();
    assert_eq!(read().await, Ok(true));
    // A Mint marker without readable intent is missing proof.
    db.collection::<Document>("sandbox_credential_issuance")
        .delete_one(doc! {"_id": "sbx_owned"})
        .await
        .unwrap();
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$set": {"credential_issuance_fence": 1_i64}},
        )
        .await
        .unwrap();
    assert_eq!(read().await, Ok(false));
    db.collection::<Document>("sandboxes")
        .update_one(
            doc! {"_id": "sbx_owned"},
            doc! {"$unset": {"credential_issuance_fence": ""}},
        )
        .await
        .unwrap();
    // A live runtime or an unavailable provider never reads as released.
    runtime.live.lock().unwrap().insert("sbx_owned".into());
    assert_eq!(read().await, Ok(false));
    runtime.live.lock().unwrap().clear();
    provider.down.store(true, Ordering::SeqCst);
    assert_eq!(read().await, Err(unavailable()));
    db.drop().await.unwrap();
}

pub(super) async fn event_count(db: &Database, id: &AccountDeletionId) -> u64 {
    db.collection::<Document>("account_deletion_events")
        .count_documents(doc! {"deletion_id": id.as_str()})
        .await
        .unwrap()
}

/// A receipt moved directly to `step`, as an earlier worker would have left it.
pub(super) async fn at_step(
    db: &Database,
    store: &MongoAccountDeletionStore,
    step: &str,
) -> AccountDeletion {
    let id = receipt(store, step).await;
    db.collection::<Document>("account_deletions")
        .update_one(doc! {"_id": id.as_str()}, doc! {"$set": {"step": step}})
        .await
        .unwrap();
    store.get(&id).await.unwrap().unwrap()
}

/// The inventory and progress a pending outcome hands back, applied to the
/// receipt as the worker's commit would.
fn resumed(deletion: &mut AccountDeletion, outcome: StepOutcome) -> checkpoint::Checkpoint {
    match outcome {
        StepOutcome::Progressed {
            inventory,
            checkpoint: Some(checkpoint),
            ..
        } => {
            deletion.inventory = inventory;
            checkpoint::Checkpoint::decode(&checkpoint.0).unwrap()
        }
        other => panic!("expected pending progress, got {other:?}"),
    }
}

/// The cursor a pending outcome hands back, proving whether the engine ran.
fn handed_back(outcome: StepOutcome) -> checkpoint::Checkpoint {
    match outcome {
        StepOutcome::Progressed {
            checkpoint: Some(checkpoint),
            ..
        } => checkpoint::Checkpoint::decode(&checkpoint.0).unwrap(),
        other => panic!("expected pending progress, got {other:?}"),
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_pre_purge_gate_rechecks_the_second_sandbox_before_any_record_page() {
    let db = database().await;
    seed(&db).await;
    sandbox(&db, OWNER, "sbx_second").await;
    put(
        &db,
        "agents",
        doc! {"_id": "agt_second", "sandbox_id": "sbx_second", "owner": OWNER, "creation_key": "second"},
    )
    .await;
    put(
        &db,
        "agent_log",
        doc! {"_id": "log_second", "agent_id": "agt_second"},
    )
    .await;
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let deletion = at_step(&db, &store, "erase_records").await;
    let owner = SubjectId::new(OWNER);
    let provider = Arc::new(Provider::default());
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, provider.clone(), runtime.clone()).await;
    let intact = || async {
        for (collection, id) in [
            ("sandboxes", "sbx_second"),
            ("agent_log", "log_owned"),
            ("agent_log", "log_second"),
        ] {
            assert!(present(&db, collection, id).await, "{collection}/{id}");
        }
    };
    let intents = db.collection::<Document>("sandbox_credential_issuance");
    let sandboxes = db.collection::<Document>("sandboxes");
    // Each fault sits only on the second Sandbox, so a first-only scan passes it.
    for fault in [
        "runtime",
        "unknown_mint",
        "late_key",
        "marker_without_intent",
    ] {
        match fault {
            "runtime" => {
                runtime.live.lock().unwrap().insert("sbx_second".into());
            }
            "unknown_mint" => {
                put(
                    &db,
                    "sandbox_credential_issuance",
                    issuance("sbx_second", OWNER, MINT),
                )
                .await;
                provider.issued.lock().unwrap().push(IssuedKey {
                    id: "unreturned".into(),
                    operation: MINT.into(),
                });
            }
            "late_key" => {
                let mut late = issuance("sbx_second", OWNER, MINT);
                late.insert("late_provider_key_id", "late-second");
                put(&db, "sandbox_credential_issuance", late).await;
                provider.active.lock().unwrap().insert("late-second".into());
            }
            _ => {
                sandboxes
                    .update_one(
                        doc! {"_id": "sbx_second"},
                        doc! {"$set": {"credential_issuance_fence": 1_i64}},
                    )
                    .await
                    .unwrap();
            }
        }
        let outcome = records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap();
        // The engine never ran: no drain window opened and no row was touched.
        let progress = handed_back(outcome);
        assert!(progress.cursor.drain_started.is_none(), "{fault}");
        assert!(progress.counts.is_empty(), "{fault}");
        intact().await;
        // Custody that the gate relies on survives the refusal.
        if fault != "runtime" && fault != "marker_without_intent" {
            assert!(present(&db, "sandbox_credential_issuance", "sbx_second").await);
        }
        runtime.live.lock().unwrap().clear();
        provider.issued.lock().unwrap().clear();
        provider.active.lock().unwrap().clear();
        intents.delete_many(doc! {}).await.unwrap();
        sandboxes
            .update_one(
                doc! {"_id": "sbx_second"},
                doc! {"$unset": {"credential_issuance_fence": ""}},
            )
            .await
            .unwrap();
    }
    // An orphaned native resource of the scope holds every page.
    runtime
        .native
        .lock()
        .unwrap()
        .push("pod:orphan-of-second".into());
    let progress = handed_back(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap(),
    );
    assert!(progress.cursor.drain_started.is_none());
    intact().await;
    runtime.native.lock().unwrap().clear();
    // A census that cannot attribute a child keeps every page pending.
    runtime.native_down.store(true, Ordering::SeqCst);
    assert_eq!(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default(),
        )
        .await
        .unwrap_err(),
        unavailable()
    );
    intact().await;
    runtime.native_down.store(false, Ordering::SeqCst);
    // An unreadable provider is a retry at this step, never a pass.
    provider.down.store(true, Ordering::SeqCst);
    assert_eq!(
        records::run(
            &erasure,
            &deletion,
            &owner,
            checkpoint::Checkpoint::default()
        )
        .await
        .unwrap_err(),
        unavailable()
    );
    intact().await;
    provider.down.store(false, Ordering::SeqCst);
    // With every authority clean, the first run makes the retained identities
    // durable without erasing; the next runs the qualified engine and opens the drain.
    let mut deletion = deletion.clone();
    let first = records::run(
        &erasure,
        &deletion,
        &owner,
        checkpoint::Checkpoint::default(),
    )
    .await
    .unwrap();
    let retained = resumed(&mut deletion, first);
    assert!(retained.cursor.drain_started.is_none());
    assert!(deletion
        .inventory
        .sandboxes
        .contains(&"sbx_second".to_owned()));
    intact().await;
    let opened = handed_back(
        records::run(&erasure, &deletion, &owner, retained)
            .await
            .unwrap(),
    );
    assert!(opened.cursor.drain_started.is_some());
    assert_eq!(
        opened.qualification.as_ref().unwrap().effective_bound_secs,
        120
    );
    // A provider change before the next page is seen fresh: no further engine call.
    runtime.live.lock().unwrap().insert("sbx_second".into());
    let held = handed_back(
        records::run(&erasure, &deletion, &owner, opened)
            .await
            .unwrap(),
    );
    assert!(held.cursor.drain_started.is_some());
    intact().await;
    db.drop().await.unwrap();
}

/// Document objects under owner prefixes, listed one key per page.
#[derive(Default)]
struct Objects {
    keys: Mutex<BTreeSet<String>>,
    unsupported: AtomicBool,
    unlistable: AtomicBool,
}

#[async_trait::async_trait]
impl DocumentBlobMaintenance for Objects {
    async fn delete(
        &self,
        key: &str,
    ) -> Result<
        layer2_core::document_artifacts::BlobDeletion,
        layer2_core::document_artifacts::BlobMaintenanceError,
    > {
        self.keys.lock().unwrap().remove(key);
        Ok(layer2_core::document_artifacts::BlobDeletion::Deleted)
    }
    async fn list(
        &self,
        prefix: &str,
        cursor: Option<&str>,
    ) -> Result<
        layer2_core::document_artifacts::BlobPage,
        layer2_core::document_artifacts::BlobMaintenanceError,
    > {
        if self.unlistable.load(Ordering::SeqCst) {
            return Err(layer2_core::document_artifacts::DocumentError::Unavailable.into());
        }
        let keys = self.keys.lock().unwrap();
        let mut matching = keys.iter().filter(|key| {
            key.starts_with(prefix) && cursor.is_none_or(|after| key.as_str() > after)
        });
        let first = matching.next().cloned();
        let next = matching.next().map(|_| first.clone().unwrap());
        Ok(layer2_core::document_artifacts::BlobPage {
            keys: first.into_iter().collect(),
            next,
        })
    }
    fn deletion_supported(&self) -> bool {
        !self.unsupported.load(Ordering::SeqCst)
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn objects_are_deleted_by_returned_key_and_relisted_until_a_complete_empty_listing() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let deletion = at_step(&db, &store, "erase_objects").await;
    let owner = SubjectId::new(OWNER);
    let prefix = objects::object_prefix(&owner);
    let foreign = format!(
        "{}doc_b/source.md",
        objects::object_prefix(&SubjectId::new(OTHER))
    );
    let objects = Arc::new(Objects::default());
    objects.keys.lock().unwrap().extend([
        format!("{prefix}doc_a/one.md"),
        format!("{prefix}doc_a/two.md"),
        foreign.clone(),
    ]);
    let sandboxes = MongoSandboxStore::open(db.client(), db.name())
        .await
        .unwrap();
    let erasure = ErasureExecutor::new(
        db.clone(),
        Arc::new(sandboxes),
        Arc::new(Runtime::default()),
        Arc::new(Provider::default()),
        options(),
        DEPLOYMENT.into(),
    )
    .with_blobs(Some(objects.clone()));
    // Refused deletion while an owner object exists is a typed block.
    objects.unsupported.store(true, Ordering::SeqCst);
    assert_eq!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap_err(),
        ErasureFailure::Blocked {
            reason: ErasureBlock::ObjectStoreRefused {
                reason: ErasureFailureCode::Unsupported
            }
        }
    );
    objects.unsupported.store(false, Ordering::SeqCst);
    // One returned page is deleted per run; only a fresh empty listing completes.
    for remaining in [1, 0] {
        assert!(matches!(
            objects::erase_objects(&erasure, &deletion, &owner)
                .await
                .unwrap(),
            StepOutcome::Progressed { .. }
        ));
        let owned = objects
            .keys
            .lock()
            .unwrap()
            .iter()
            .filter(|key| key.starts_with(&prefix))
            .count();
        assert_eq!(owned, remaining);
    }
    // A failed final listing keeps the step open.
    objects.unlistable.store(true, Ordering::SeqCst);
    assert_eq!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap_err(),
        unavailable()
    );
    objects.unlistable.store(false, Ordering::SeqCst);
    assert!(matches!(
        objects::erase_objects(&erasure, &deletion, &owner)
            .await
            .unwrap(),
        StepOutcome::Inventoried { .. }
    ));
    assert!(objects.keys.lock().unwrap().contains(&foreign));
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_live_publication_claim_is_exclusive_and_a_stale_one_recovers() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    // Nothing is published before a completing transaction commits a row.
    publish_unpublished(&db).await;
    assert!(lines.drain_lines().is_empty());
    let evidence = r#"{"receipt_id":"acd_fixture","sandbox_ids_sha256":"00","started_at_ms":1000,"deadline_at_ms":121000,"deadline_reached_at_ms":121500,"qualified_minimum_ms":120000,"fence_recheck_new_rows":0}"#;
    let live = mongodb::bson::DateTime::now();
    put(
        &db,
        DRAIN_EVIDENCE,
        doc! {"_id": "acd_fixture", "evidence": evidence, "committed_at": "2026-12-04T00:02:03Z", "published": false, "claim": {"token": "crashed-publisher", "at": live}},
    )
    .await;
    publish_unpublished(&db).await;
    assert!(
        lines.drain_lines().is_empty(),
        "a live claim excludes other publishers"
    );
    let stale = mongodb::bson::DateTime::from_millis(live.timestamp_millis() - 61_000);
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": "acd_fixture"},
            doc! {"$set": {"claim.at": stale}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    let published = lines.drain_lines();
    assert_eq!(published.len(), 1);
    assert_eq!(
        published[0].2,
        "account_erasure_transaction_drain_committed receipt_id=acd_fixture sandbox_ids_sha256=00 started_at_ms=1000 deadline_at_ms=121000 deadline_reached_at_ms=121500 qualified_minimum_ms=120000 fence_recheck_new_rows=0 committed_at=2026-12-04T00:02:03Z"
    );
    let row = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .find_one(doc! {"_id": "acd_fixture"})
        .await
        .unwrap()
        .unwrap();
    assert!(row.get_bool("published").unwrap());
    // The superseded claim cannot acknowledge, and a published row is never reprinted.
    let acknowledged = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": "acd_fixture", "claim.token": "crashed-publisher"},
            doc! {"$set": {"published": true}},
        )
        .await
        .unwrap();
    assert_eq!(acknowledged.matched_count, 0);
    publish_unpublished(&db).await;
    assert_eq!(lines.drain_lines().len(), 1);
    db.drop().await.unwrap();
}

/// Run the supervised publisher until a new evidence line appears.
async fn publish_until_a_line(db: &Database, lines: &Lines, before: usize) {
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let publisher = publish_until(db, Duration::from_millis(500), async {
        let _ = stopped.await;
    });
    let watcher = async {
        let deadline = Instant::now() + Duration::from_secs(30);
        while lines.drain_lines().len() == before {
            assert!(
                Instant::now() < deadline,
                "the idle publisher never retried"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        stop.send(()).unwrap();
    };
    tokio::join!(publisher, watcher);
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn an_idle_worker_publishes_a_sole_abandoned_row_once_its_claim_expires() {
    let lines = Lines::default();
    let _guard =
        tracing::subscriber::set_default(tracing_subscriber::registry().with(lines.clone()));
    let db = database().await;
    // The row a real completing transaction wrote, left claimed by a process
    // that restarted inside the claim window.
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let (id, completed_at) = completed_receipt(&db, &store).await;
    let claimed = |token: &str| {
        let at = mongodb::bson::DateTime::from_millis(
            mongodb::bson::DateTime::now().timestamp_millis() - 55_000,
        );
        doc! {"token": token, "at": at}
    };
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"claim": claimed("crashed-before-emit")}},
        )
        .await
        .unwrap();
    publish_unpublished(&db).await;
    assert!(
        lines.drain_lines().is_empty(),
        "the claim is still live at restart"
    );
    // No other receipt completes and nothing restarts: the idle retry publishes.
    publish_until_a_line(&db, &lines, 0).await;
    let first = lines.drain_lines();
    assert_eq!(first.len(), 1);
    assert!(first[0].2.contains(&format!("receipt_id={}", id.as_str())));
    assert!(first[0]
        .2
        .ends_with(&format!("committed_at={completed_at}")));
    // A crash after emit and before acknowledgement replays identical fields.
    db.collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str()},
            doc! {"$set": {"published": false, "claim": claimed("crashed-after-emit")}},
        )
        .await
        .unwrap();
    publish_until_a_line(&db, &lines, 1).await;
    let replayed = lines.drain_lines();
    assert_eq!(replayed.len(), 2);
    assert_eq!(replayed[1], replayed[0]);
    // The abandoned claim cannot acknowledge the reclaimed row.
    let stale_ack = db
        .collection::<Document>(DRAIN_EVIDENCE)
        .update_one(
            doc! {"_id": id.as_str(), "claim.token": "crashed-after-emit"},
            doc! {"$set": {"published": false}},
        )
        .await
        .unwrap();
    assert_eq!(stale_ack.matched_count, 0);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_qualification_binds_database_cohort_evidence_and_live_lifetime() {
    let db = database().await;
    let erasure = executor(&db, Arc::default(), Arc::default()).await;
    let qualifications = db.collection::<Document>(QUALIFICATIONS);
    let valid = doc! {
        "_id": "current", "evidence_sha256": "a".repeat(64),
        "deployment_id": DEPLOYMENT, "database": db.name(),
        "writer_cohort": format!("{DEPLOYMENT}/{}", db.name()),
        "qualified_lifetime_secs": 60_i64, "finality_secs": 120_i64,
    };
    let required = ErasureFailure::Blocked {
        reason: ErasureBlock::CohortInterventionRequired {
            reason: "transaction_drain_qualification_required".into(),
        },
    };
    let exceeded = ErasureFailure::Blocked {
        reason: ErasureBlock::CohortInterventionRequired {
            reason: "transaction_lifetime_exceeds_qualification".into(),
        },
    };
    for (field, value, expected) in [
        (
            "database",
            mongodb::bson::Bson::from("another_database"),
            &required,
        ),
        (
            "writer_cohort",
            mongodb::bson::Bson::from(format!("{DEPLOYMENT}/another")),
            &required,
        ),
        (
            "evidence_sha256",
            mongodb::bson::Bson::from("A".repeat(64)),
            &required,
        ),
        (
            "evidence_sha256",
            mongodb::bson::Bson::from("a".repeat(63)),
            &required,
        ),
        (
            "unexpected_field",
            mongodb::bson::Bson::from(true),
            &required,
        ),
        // The live server lifetime (60 s) exceeds a 59 s qualification.
        (
            "qualified_lifetime_secs",
            mongodb::bson::Bson::Int64(59),
            &exceeded,
        ),
    ] {
        let mut record = valid.clone();
        record.insert(field, value.clone());
        qualifications.delete_many(doc! {}).await.unwrap();
        qualifications.insert_one(record).await.unwrap();
        assert_eq!(
            &records::qualify(&erasure).await.unwrap_err(),
            expected,
            "{field}={value}"
        );
    }
    qualifications.delete_many(doc! {}).await.unwrap();
    qualifications.insert_one(valid).await.unwrap();
    let (_, identity) = records::qualify(&erasure).await.unwrap();
    assert_eq!(identity.effective_bound_secs, 120);
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_final_count_follows_an_empty_page_continuation_to_the_ninth_sandbox() {
    let db = database().await;
    let owner = SubjectId::new(OWNER);
    let inventory = ErasureInventory {
        sandboxes: (1..=9).map(|n| format!("sbx_{n}")).collect(),
        ..ErasureInventory::default()
    };
    // Only the ninth Sandbox's range holds a linked Agent, with no owner match.
    put(
        &db,
        "agents",
        doc! {"_id": "agt_ninth", "sandbox_id": "sbx_9"},
    )
    .await;
    super::super::indexes::ensure(&db).await.unwrap();
    let contexts = context::load_cohort(
        &db,
        &[Target {
            subject: &owner,
            inventory: &inventory,
        }],
    )
    .await
    .unwrap();
    let entry = catalog::ERASURE
        .iter()
        .find(|entry| entry.collection == "agents")
        .unwrap();
    // Eight empty ranges end the first page with a continuation, not completion.
    let first = super::super::indexed::page(&db, entry, &contexts, None, None)
        .await
        .unwrap();
    assert!(first.rows.is_empty() && !first.complete && first.selector.is_some());
    assert_eq!(residue::owner_rows(&db, entry, &contexts).await.unwrap(), 1);
    db.collection::<Document>("agents")
        .delete_one(doc! {"_id": "agt_ninth"})
        .await
        .unwrap();
    assert_eq!(residue::owner_rows(&db, entry, &contexts).await.unwrap(), 0);
    db.drop().await.unwrap();
}

/// An Event Gateway whose owner records the test controls.
#[derive(Default)]
struct Gateway {
    connections: AtomicUsize,
    down: AtomicBool,
}

#[async_trait::async_trait]
impl GatewayResidue for Gateway {
    async fn owner_records(&self, _: &SubjectId) -> Result<u64, String> {
        if self.down.load(Ordering::SeqCst) {
            return Err("gateway unavailable".into());
        }
        Ok(self.connections.load(Ordering::SeqCst) as u64)
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn final_verification_reads_every_authority_over_the_accumulated_scope() {
    let db = database().await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut deletion = at_step(&db, &store, "verify_no_residue").await;
    // EraseRecords already erased the request's own owner-keyed admission fence.
    db.collection::<Document>("sandbox_admissions")
        .delete_many(doc! {})
        .await
        .unwrap();
    // A Sandbox discovered after the original census joins the scope.
    deletion.inventory.sandboxes.push("sbx_late".into());
    let reached = mongodb::bson::DateTime::now().timestamp_millis() - 1_000;
    let checkpoint = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        drain: Some(super::super::DrainReceipt {
            started_at_ms: reached - 120_000,
            deadline_at_ms: reached,
            reached_at_ms: reached,
            qualified_ms: 120_000,
        }),
        ..checkpoint::Checkpoint::default()
    };
    let owner = SubjectId::new(OWNER);
    let runtime = Arc::new(Runtime::default());
    let gateway = Arc::new(Gateway::default());
    let objects = Arc::new(Objects::default());
    let erasure = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_gateway(Some(gateway.clone()))
        .with_blobs(Some(objects.clone()));
    let verify = |checkpoint: checkpoint::Checkpoint| {
        let (erasure, deletion, owner) = (&erasure, &deletion, &owner);
        async move { residue::run(erasure, deletion, owner, &checkpoint).await }
    };
    let blocked = |outcome: Result<StepOutcome, ErasureFailure>| match outcome {
        Ok(StepOutcome::Verified {
            residue,
            checkpoint: None,
        }) if !residue.is_zero() => residue,
        other => panic!("expected a residue block, got {other:?}"),
    };
    // A runtime of the late Sandbox survives: a typed residue, never a defer.
    runtime.live.lock().unwrap().insert("sbx_late".into());
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).homes,
        vec!["runtime:sbx_late".to_owned()]
    );
    runtime.live.lock().unwrap().clear();
    // An orphaned Claim, Pod and PVC with no Home receipt are typed residue.
    *runtime.native.lock().unwrap() = vec![
        "claim:orphan".to_owned(),
        "pod:orphan-0".to_owned(),
        "pvc:home-orphan".to_owned(),
    ];
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).homes,
        vec!["claim:orphan", "pod:orphan-0", "pvc:home-orphan"]
    );
    runtime.native.lock().unwrap().clear();
    runtime.native_down.store(true, Ordering::SeqCst);
    assert_eq!(verify(checkpoint.clone()).await.unwrap_err(), unavailable());
    runtime.native_down.store(false, Ordering::SeqCst);
    // A detached Gateway connection survives after AM's local rows are clean.
    gateway.connections.store(1, Ordering::SeqCst);
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records[super::gateway::CONNECTIONS],
        1
    );
    gateway.connections.store(0, Ordering::SeqCst);
    // A failed Gateway read is unknown: the step stays pending.
    gateway.down.store(true, Ordering::SeqCst);
    assert_eq!(verify(checkpoint.clone()).await.unwrap_err(), unavailable());
    gateway.down.store(false, Ordering::SeqCst);
    // An object left under the owner prefix is a typed residue.
    objects
        .keys
        .lock()
        .unwrap()
        .insert(format!("{}doc_a/one.md", objects::object_prefix(&owner)));
    assert_eq!(blocked(verify(checkpoint.clone()).await).objects, 1);
    objects.keys.lock().unwrap().clear();
    // Without a configured object store nothing proves historical objects
    // absent: the receipt stays pending.
    let no_store = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_gateway(Some(gateway.clone()));
    assert_eq!(
        residue::run(&no_store, &deletion, &owner, &checkpoint)
            .await
            .unwrap_err(),
        unavailable()
    );
    // Every authority read and clean: the completion evidence is produced.
    match verify(checkpoint.clone()).await.unwrap() {
        StepOutcome::Verified {
            residue,
            checkpoint: Some(_),
        } => assert!(residue.is_zero()),
        other => panic!("expected completion evidence, got {other:?}"),
    }
    // A provider binding the owner still holds is residue even when the
    // Gateway reports nothing.
    put(
        &db,
        "provider_bindings",
        doc! {"_id": "bnd_detached", "record": {"owner": OWNER}},
    )
    .await;
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records["provider_bindings"],
        1
    );
    db.collection::<Document>("provider_bindings")
        .delete_one(doc! {"_id": "bnd_detached"})
        .await
        .unwrap();
    // A detached binding conversation, written by the production serializer
    // with its binding already gone, is found through conversation history and
    // blocks until it is erased; a foreign conversation is never counted.
    let conversation = |owner: &str, binding: &str| {
        let at = layer2_core::now_rfc3339();
        crate::store::bindings::documents::conversation_document(
            &layer2_core::sandbox::binding::BindingConversation {
                binding_id: binding.into(),
                profile_transfer: None,
                borrowed: false,
                generation: 1,
                conversation_id: format!("conversation_{binding}"),
                owner: SubjectId::new(owner),
                sandbox_id: layer2_core::SandboxId("sbx_original".into()),
                workspace_id: layer2_core::WorkspaceId::generate(),
                agent_id: layer2_core::AgentId::generate(),
                worktree_id: layer2_core::WorktreeId::generate(),
                state: layer2_core::sandbox::binding::BindingConversationState::Ready,
                created_at: at.clone(),
                updated_at: at,
                revision: 1,
            },
        )
        .unwrap()
    };
    put(
        &db,
        "binding_conversations",
        conversation(OWNER, "bnd_detached"),
    )
    .await;
    put(
        &db,
        "binding_conversations",
        conversation(OTHER, "bnd_foreign"),
    )
    .await;
    assert_eq!(
        blocked(verify(checkpoint.clone()).await).records["binding_conversations"],
        1
    );
    db.collection::<Document>("binding_conversations")
        .delete_one(doc! {"binding_id": "bnd_detached"})
        .await
        .unwrap();
    match verify(checkpoint.clone()).await.unwrap() {
        StepOutcome::Verified {
            residue,
            checkpoint: Some(_),
        } => assert!(residue.is_zero()),
        other => panic!("expected completion evidence once cleared, got {other:?}"),
    }
    assert_eq!(
        db.collection::<Document>("binding_conversations")
            .count_documents(doc! {"binding_id": "bnd_foreign"})
            .await
            .unwrap(),
        1
    );
    // Without a configured Gateway authority nothing proves it empty.
    let unconfigured = executor(&db, Arc::default(), runtime.clone())
        .await
        .with_blobs(Some(objects.clone()));
    assert_eq!(
        residue::run(&unconfigured, &deletion, &owner, &checkpoint)
            .await
            .unwrap_err(),
        unavailable()
    );
    db.drop().await.unwrap();
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn a_provider_change_after_a_successful_page_stops_the_next_page() {
    let db = database().await;
    seed(&db).await;
    let rows: Vec<Document> = (0..1_200)
        .map(|n| doc! {"_id": format!("log_page_{n:05}"), "agent_id": "agt_owned", "seq": i64::from(n) + 1})
        .collect();
    db.collection::<Document>("agent_log")
        .insert_many(rows)
        .await
        .unwrap();
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let mut deletion = at_step(&db, &store, "erase_records").await;
    let owner = SubjectId::new(OWNER);
    let runtime = Arc::new(Runtime::default());
    let erasure = executor(&db, Arc::default(), runtime.clone()).await;
    // Owner rows reachable from the personal Sandbox.
    let logs = || async {
        db.collection::<Document>("agent_log")
            .count_documents(doc! {"agent_id": "agt_owned"})
            .await
            .unwrap()
            + db.collection::<Document>("agents")
                .count_documents(doc! {"_id": "agt_owned"})
                .await
                .unwrap()
    };
    // Run bounded pages (with the fixture's zero-length drain) until one erases.
    let mut checkpoint = checkpoint::Checkpoint::default();
    for _ in 0..400 {
        checkpoint.cursor.test_drain_seconds = Some(0);
        let outcome = records::run(&erasure, &deletion, &owner, checkpoint)
            .await
            .unwrap();
        checkpoint = resumed(&mut deletion, outcome);
        if !checkpoint.counts.is_empty() {
            break;
        }
    }
    let after_first = logs().await;
    assert!(
        !checkpoint.counts.is_empty(),
        "a destructive page committed its counts"
    );
    let counts = checkpoint.counts.clone();
    // The provider changes between two destructive pages: no next page runs.
    runtime.live.lock().unwrap().insert("sbx_owned".into());
    checkpoint.cursor.test_drain_seconds = Some(0);
    let held = handed_back(
        records::run(&erasure, &deletion, &owner, checkpoint)
            .await
            .unwrap(),
    );
    assert_eq!(logs().await, after_first);
    assert_eq!(held.counts, counts);
    assert!(present(&db, "sandboxes", "sbx_owned").await);
    db.drop().await.unwrap();
}

/// A receipt completed through the store's real completing transaction,
/// which writes its identity-free evidence row.
pub(super) async fn completed_receipt(
    db: &Database,
    store: &MongoAccountDeletionStore,
) -> (AccountDeletionId, String) {
    let requested = at_step(db, store, "verify_no_residue").await;
    let mut claimed = store
        .claim_due(
            "replica-a",
            &layer2_core::now_rfc3339(),
            Duration::from_secs(30),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, requested.id);
    let lease = claimed.work.lease.clone().unwrap();
    let at = layer2_core::now_rfc3339();
    claimed.residue = Some(layer2_core::account_deletion::ResidueReport {
        keys: layer2_core::account_deletion::KeyReceipt {
            remaining: 0,
            empty_at: Some(at.clone()),
        },
        ..Default::default()
    });
    let revision = claimed.revision;
    let event = claimed
        .complete(lease.fence, &at, Duration::from_secs(3600))
        .unwrap();
    let census = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        ..checkpoint::Checkpoint::default()
    };
    let drain = super::super::DrainReceipt {
        started_at_ms: 1_000,
        deadline_at_ms: 121_000,
        reached_at_ms: 121_000,
        qualified_ms: 120_000,
    };
    let evidence = evidence::completion(&claimed, &census, &drain);
    store
        .commit_checkpointed(
            claimed.clone(),
            vec![event],
            revision,
            Some(&lease.token),
            Some(evidence),
        )
        .await
        .unwrap();
    (claimed.id, claimed.completed_at.unwrap())
}

/// One worker tick that commits, then the receipt it left.
async fn tick_once(
    erasure: &AccountErasureWorker,
    store: &MongoAccountDeletionStore,
    id: &AccountDeletionId,
) -> AccountDeletion {
    let deadline = Instant::now() + Duration::from_secs(20);
    while matches!(erasure.tick().await.unwrap(), ErasureTick::Idle) {
        assert!(Instant::now() < deadline, "the receipt never came due");
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    store.get(id).await.unwrap().unwrap()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a replica set"]
async fn the_worker_holds_pages_and_completion_until_the_native_census_resolves() {
    let db = database().await;
    seed(&db).await;
    qualify(&db, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&db).await.unwrap();
    let runtime = Arc::new(Runtime::default());
    let erasure = worker(
        &store,
        executor(&db, Arc::default(), runtime.clone())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    let deletion = at_step(&db, &store, "erase_records").await;
    let custody = || async {
        for (collection, id) in [
            ("sandboxes", "sbx_owned"),
            ("agents", "agt_owned"),
            ("agent_log", "log_owned"),
        ] {
            assert!(present(&db, collection, id).await, "{collection}/{id}");
        }
    };
    let drain_opened = || async {
        db.collection::<Document>(PROGRESS)
            .find_one(doc! {"_id": deletion.id.as_str()})
            .await
            .unwrap()
            .and_then(|row| checkpoint::Checkpoint::decode(row.get_str("checkpoint").ok()?))
            .is_some_and(|progress| progress.cursor.drain_started.is_some())
    };
    // An unresolvable child (a failed census) retries without a page.
    runtime.native_down.store(true, Ordering::SeqCst);
    let held = tick_once(&erasure, &store, &deletion.id).await;
    assert_eq!(
        (held.status, held.step),
        (AccountDeletionStatus::Running, ErasureStep::EraseRecords)
    );
    assert_eq!(held.work.attempts, 1);
    custody().await;
    assert!(!drain_opened().await);
    // A surviving scoped Pod holds every page as well.
    runtime.native_down.store(false, Ordering::SeqCst);
    runtime.native.lock().unwrap().push("pod:orphan".into());
    let held = tick_once(&erasure, &store, &deletion.id).await;
    assert_eq!(held.step, ErasureStep::EraseRecords);
    custody().await;
    assert!(!drain_opened().await);
    // A fresh complete census permits the qualified engine: its drain opens.
    runtime.native.lock().unwrap().clear();
    for _ in 0..3 {
        tick_once(&erasure, &store, &deletion.id).await;
        if drain_opened().await {
            break;
        }
    }
    assert!(
        drain_opened().await,
        "the engine runs once the census is clean"
    );

    // At VerifyNoResidue an unresolved census leaves the receipt open with no
    // completion event or evidence; a clean one completes it.
    let clean = database().await;
    qualify(&clean, DEPLOYMENT).await;
    let store = MongoAccountDeletionStore::open(&clean).await.unwrap();
    let erasure = worker(
        &store,
        executor(&clean, Arc::default(), runtime.clone())
            .await
            .with_blobs(Some(Arc::new(Objects::default())))
            .with_gateway(Some(Arc::new(Gateway::default()))),
        "replica-a",
    );
    let verifying = at_step(&clean, &store, "verify_no_residue").await;
    // EraseRecords already erased the request's own owner-keyed admission fence.
    clean
        .collection::<Document>("sandbox_admissions")
        .delete_many(doc! {})
        .await
        .unwrap();
    let reached = mongodb::bson::DateTime::now().timestamp_millis() - 1_000;
    let progress = checkpoint::Checkpoint {
        sandbox_ids: vec!["sbx_original".into()],
        drain: Some(super::super::DrainReceipt {
            started_at_ms: reached - 120_000,
            deadline_at_ms: reached,
            reached_at_ms: reached,
            qualified_ms: 120_000,
        }),
        ..checkpoint::Checkpoint::default()
    };
    put(
        &clean,
        PROGRESS,
        doc! {"_id": verifying.id.as_str(), "receipt_revision": 0_i64, "fence": 0_i64,
        "token": "seeded", "checkpoint": progress.encode().0},
    )
    .await;
    runtime.native_down.store(true, Ordering::SeqCst);
    let open = tick_once(&erasure, &store, &verifying.id).await;
    assert_eq!(open.status, AccountDeletionStatus::Running);
    assert!(open.completed_at.is_none());
    assert!(!present(&clean, DRAIN_EVIDENCE, verifying.id.as_str()).await);
    runtime.native_down.store(false, Ordering::SeqCst);
    let completed = drive(
        &erasure,
        &store,
        &verifying.id,
        Duration::from_secs(30),
        |receipt| receipt.status != AccountDeletionStatus::Running,
    )
    .await;
    assert_eq!(
        completed.status,
        AccountDeletionStatus::Completed,
        "{:?}",
        completed.block
    );
    assert!(present(&clean, DRAIN_EVIDENCE, verifying.id.as_str()).await);
    db.drop().await.unwrap();
    clean.drop().await.unwrap();
}
