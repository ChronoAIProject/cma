//! Production stack witnesses on Tokio workers with a requested stack of
//! 2 MiB. Fixtures are built on a separate large-stack setup runtime, so only
//! the production dispatch runs on the measured workers: the retained-recovery
//! POST served by `axum::serve`, and the unpublished Runtime Update recovery
//! called as the reconciler calls it. Worker starts and request entries are
//! printed as they happen, so an aborted run still names its workers.
use super::*;
use axum::{extract::Request as HttpRequest, middleware::Next, Router};
use layer1_public::rest::{hierarchy_router, HierarchyState};
use layer2_core::{
    profiles::store::InMemoryProfileStore,
    sandbox::{
        FixedSandboxCredentialPrerequisite, HierarchyReadService, Sandbox, SandboxPolicy,
        SandboxRuntimeUpdateService, SandboxService, SandboxUnpublishedRecoveryProof,
        SandboxUnpublishedRecoverySnapshot, SandboxUnpublishedRecoveryVerifier, WorkspaceService,
    },
};
use serde_json::{json, Value};
use std::{collections::BTreeMap, future::Future, net::SocketAddr, sync::Mutex, time::Duration};
use tracing::Instrument as _;
use tracing_subscriber::{layer::SubscriberExt as _, registry::LookupSpan, Layer};

const TWO_MIB: usize = 2_097_152;
const SETUP_STACK: usize = 64 * 1024 * 1024;
const WORKER_NAME: &str = "partd-stack-worker";
const PHASE: &str = "runtime loss transaction phase";
const RECOVERY_STAGE: &str = "unpublished recovery stage";

#[derive(Clone, Debug, PartialEq, Eq)]
struct Site {
    thread: String,
    id: String,
    stack: usize,
}

fn site() -> Site {
    let current = std::thread::current();
    Site {
        thread: current.name().unwrap_or("<unnamed>").to_owned(),
        id: format!("{:?}", current.id()),
        stack: os_stack_size(),
    }
}

fn page_size() -> usize {
    // SAFETY: sysconf only reads a process-wide constant.
    usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).unwrap()
}

#[cfg(target_os = "macos")]
fn os_stack_size() -> usize {
    // SAFETY: reads the calling thread's own stack attribute.
    unsafe { libc::pthread_get_stacksize_np(libc::pthread_self()) }
}

/// Darwin reports a small platform allowance above the requested size; the
/// raw value is printed with the page size. Linux reports the request.
#[cfg(target_os = "macos")]
fn check_stack(requested: usize, reported: usize) -> bool {
    (requested..=requested + 65_536).contains(&reported)
}

#[cfg(target_os = "linux")]
fn os_stack_size() -> usize {
    let mut attr = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
    let mut base = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: the attribute is initialized by pthread_getattr_np for the
    // calling thread and destroyed after its stack is read.
    unsafe {
        assert_eq!(
            libc::pthread_getattr_np(libc::pthread_self(), attr.as_mut_ptr()),
            0
        );
        assert_eq!(
            libc::pthread_attr_getstack(attr.as_ptr(), &mut base, &mut size),
            0
        );
        libc::pthread_attr_destroy(attr.as_mut_ptr());
    }
    size
}

#[cfg(target_os = "linux")]
fn check_stack(requested: usize, reported: usize) -> bool {
    requested == reported
}

#[derive(Clone, Debug)]
struct Marker {
    fields: BTreeMap<String, String>,
    label: Option<String>,
    site: Site,
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<Marker>>>);

struct Label(String);

struct Fields(BTreeMap<String, String>);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl<S> Layer<S> for Capture
where
    S: tracing::Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        id: &tracing::span::Id,
        ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields(BTreeMap::new());
        attrs.record(&mut fields);
        if let (Some(label), Some(span)) = (fields.0.remove("witness"), ctx.span(id)) {
            span.extensions_mut().insert(Label(label));
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: tracing_subscriber::layer::Context<'_, S>) {
        let mut fields = Fields(BTreeMap::new());
        event.record(&mut fields);
        let label = ctx.event_scope(event).and_then(|scope| {
            scope
                .from_root()
                .find_map(|span| span.extensions().get::<Label>().map(|l| l.0.clone()))
        });
        self.0.lock().unwrap().push(Marker {
            fields: fields.0,
            label,
            site: site(),
        });
    }
}

impl Capture {
    fn install() -> Self {
        let capture = Self::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(capture.clone()),
        )
        .expect("run each stack witness in its own process");
        capture
    }

    fn matching(&self, message: &str, pairs: &[(&str, &str)]) -> Vec<Marker> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|marker| {
                marker.fields.get("message").map(String::as_str) == Some(message)
                    && pairs
                        .iter()
                        .all(|(k, v)| marker.fields.get(*k).map(String::as_str) == Some(*v))
            })
            .cloned()
            .collect()
    }
}

struct Workers {
    runtime: tokio::runtime::Runtime,
    started: Arc<Mutex<Vec<Site>>>,
    stack: usize,
}

impl Workers {
    fn new(stack: usize) -> Self {
        let started = Arc::new(Mutex::new(Vec::new()));
        let record = started.clone();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name(WORKER_NAME)
            .thread_stack_size(stack)
            .on_thread_start(move || {
                let site = site();
                eprintln!(
                    "partd-witness worker-start {site:?} requested={stack} page={}",
                    page_size()
                );
                record.lock().unwrap().push(site);
            })
            .enable_all()
            .build()
            .unwrap();
        Self {
            runtime,
            started,
            stack,
        }
    }

    /// Every thread the runtime started, and every marker site, ran on a
    /// worker with the requested OS stack size.
    fn verify(&self, sites: impl IntoIterator<Item = (String, Site)>) {
        let started = self.started.lock().unwrap().clone();
        assert!(started.len() >= 2, "workers started: {started:?}");
        let ids: Vec<_> = started.iter().map(|site| site.id.clone()).collect();
        let sites: Vec<_> = sites.into_iter().collect();
        assert!(!sites.is_empty());
        for (what, site) in started
            .into_iter()
            .map(|site| ("started".to_owned(), site))
            .chain(sites)
        {
            eprintln!(
                "partd-witness site {what}: {site:?} requested={} page={}",
                self.stack,
                page_size()
            );
            assert_eq!(site.thread, WORKER_NAME, "{what}: {site:?}");
            assert!(ids.contains(&site.id), "{what}: {site:?} not in {ids:?}");
            assert!(check_stack(self.stack, site.stack), "{what}: {site:?}");
        }
    }
}

fn setup_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("partd-fixture-setup")
        .thread_stack_size(SETUP_STACK)
        .enable_all()
        .build()
        .unwrap()
}

/// Polls `future` on a worker of `runtime`; the calling thread only joins it.
fn on<T: Send + 'static>(
    runtime: &tokio::runtime::Runtime,
    future: impl Future<Output = T> + Send + 'static,
) -> T {
    match runtime.block_on(runtime.spawn(future)) {
        Ok(value) => value,
        Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
        Err(error) => panic!("{error}"),
    }
}

/// The measured workers set their stack size explicitly. Record the
/// inherited setting, which the qualification runner leaves unset.
fn record_environment(witness: &str) {
    eprintln!(
        "partd-witness {witness} RUST_MIN_STACK={:?} page={}",
        std::env::var_os("RUST_MIN_STACK"),
        page_size()
    );
}

struct Fixture {
    client: mongodb::Client,
    name: String,
    store: Arc<MongoSandboxStore>,
    operations: Arc<crate::store::operation::MongoOperationStore>,
    child: Agent,
    parent: Sandbox,
}

async fn fixture(id: &'static str, legacy_child: bool) -> Fixture {
    let (client, name, store) = database().await;
    let child = if legacy_child {
        live(&store, id, true).await
    } else {
        super::super::super::mongo_fixtures::reopen_fixture(&store, id)
            .await
            .snapshot
            .retained
            .agents[0]
            .clone()
    };
    let parent = store.get_sandbox(&child.sandbox_id).await.unwrap().unwrap();
    let operations = Arc::new(
        crate::store::operation::MongoOperationStore::open(&client, &name)
            .await
            .unwrap(),
    );
    Fixture {
        client,
        name,
        store: Arc::new(store),
        operations,
        child,
        parent,
    }
}

fn verifier(arrivals: usize) -> Arc<Verifier> {
    Arc::new(Verifier {
        calls: AtomicUsize::new(0),
        arrivals: (arrivals > 1).then(|| tokio::sync::Barrier::new(arrivals)),
    })
}

/// Proves an idle retained runtime as the store fixtures do.
struct IdleProof;

#[async_trait::async_trait]
impl RetainedReopenVerifier for IdleProof {
    async fn verify(
        &self,
        snapshot: &RetainedReopenSnapshot,
    ) -> Result<RetainedReopenProof, SandboxStoreError> {
        Ok(legacy_request(snapshot.clone(), "a".repeat(64)).proof)
    }

    async fn verify_suspended(
        &self,
        _: &RetainedReopenSnapshot,
    ) -> Result<RetainedSuspendedReopenProof, SandboxStoreError> {
        panic!("idle admission must not attempt suspended reopening")
    }
}

#[derive(Clone, Copy)]
struct Admission {
    idle: bool,
    suspended: bool,
    repeat: bool,
}

const SUSPENDED: Admission = Admission {
    idle: false,
    suspended: true,
    repeat: false,
};

type Entries = Arc<Mutex<Vec<(String, Site)>>>;

/// The ordinary hierarchy router and retained reopening service. The outer
/// test layer only adds the caller identity, records the entry worker and
/// labels the request's tracing span.
fn recovery_router(
    fixture: &Fixture,
    store: Arc<MongoSandboxStore>,
    verifier: Arc<dyn RetainedReopenVerifier>,
    admission: Admission,
    entries: Entries,
) -> Router {
    let profiles = Arc::new(InMemoryProfileStore::default());
    let state = HierarchyState::new(
        SandboxService::new(
            store.clone(),
            profiles.clone(),
            SandboxPolicy::default(),
            Arc::new(FixedSandboxCredentialPrerequisite::Ready),
        ),
        WorkspaceService::new(store.clone(), profiles),
        HierarchyReadService::new(store.clone()),
        fixture.operations.clone(),
    )
    .with_retained_reopening(Arc::new(
        RetainedReopenService::new(store, verifier, admission.idle)
            .with_suspended_admission(admission.suspended)
            .with_repeat_admission(admission.repeat),
    ));
    let owner = fixture.parent.owner.clone();
    hierarchy_router(state).layer(axum::middleware::from_fn(
        move |mut request: HttpRequest, next: Next| {
            let owner = owner.clone();
            let entries = entries.clone();
            async move {
                let label = request
                    .headers()
                    .get("x-witness")
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("unlabeled")
                    .to_owned();
                let entry = site();
                eprintln!("partd-witness request-entry {label}: {entry:?}");
                entries.lock().unwrap().push((label.clone(), entry));
                request
                    .extensions_mut()
                    .insert(layer1_public::AuthenticatedSubject(owner));
                request
                    .extensions_mut()
                    .insert(Authorization::new([Capability::UseOwnSandboxes]));
                let span = tracing::info_span!("partd_witness", witness = %label);
                next.run(request).instrument(span).await
            }
        },
    ))
}

fn serve(workers: &Workers, router: Router) -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    workers.runtime.spawn(async move {
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        axum::serve(listener, router).await.unwrap();
    });
    address
}

async fn post(
    address: SocketAddr,
    id: SandboxId,
    revision: u64,
    key: &'static str,
    label: &'static str,
) -> (u16, Value) {
    let reply = reqwest::Client::new()
        .post(format!(
            "http://{address}/api/v1/sandboxes/{id}/runtime-recovery"
        ))
        .header("content-type", "application/json")
        .header("idempotency-key", key)
        .header("x-witness", label)
        .body(
            json!({"expected_revision": revision, "confirm_same_image_recovery": true}).to_string(),
        )
        .timeout(Duration::from_secs(120))
        .send()
        .await
        .unwrap();
    let status = reply.status().as_u16();
    let bytes = reply.bytes().await.unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    eprintln!("partd-witness reply {label}: {status} {body}");
    (status, body)
}

/// The settlement read the legacy Agent log in full on a measured worker,
/// within the labelled request.
fn complete_legacy_scan(capture: &Capture, label: &str) -> Vec<(String, Site)> {
    let scans: Vec<_> = capture
        .matching(PHASE, &[("stage", "log_full"), ("outcome", "complete")])
        .into_iter()
        .filter(|marker| marker.label.as_deref() == Some(label))
        .collect();
    assert!(!scans.is_empty(), "no complete log_full scan for {label}");
    scans
        .into_iter()
        .map(|marker| {
            eprintln!("partd-witness scan {label}: {marker:?}");
            let documents: u64 = marker.fields["documents"].parse().unwrap();
            assert!(documents > 0, "{marker:?}");
            (format!("log_full {label}"), marker.site)
        })
        .collect()
}

/// The durable effects of one committed suspended reopening, bound to its
/// HTTP reply: receipt, exclusion digest, event sequence, revision,
/// generation, Revive lease and the settled legacy child.
async fn admitted(
    fixture: &Fixture,
    body: &Value,
    expected_revision: u64,
    before: &[SandboxEvent],
) {
    let id = &fixture.parent.id;
    let store = &fixture.store;
    let operation = body["operation_id"].as_str().unwrap();
    assert_eq!(body["revision"], expected_revision + 1);
    let persisted = row(store, id).await;
    let receipt = pair(&persisted).unwrap().unwrap();
    let marker: Exclusion =
        mongodb::bson::deserialize_from_bson(persisted.get(FIELD).cloned().unwrap()).unwrap();
    assert_eq!(marker.receipt_sha256, receipt_digest(&receipt).unwrap());
    // Exactly one new event, after the unchanged earlier history.
    let log = store.sandbox_events(id, 0, 20).await.unwrap();
    assert_eq!(log.len(), before.len() + 1);
    assert_eq!(&log[..before.len()], before);
    let sandbox = store.get_sandbox(id).await.unwrap().unwrap();
    assert_eq!(sandbox.revision, expected_revision + 1);
    assert_eq!(sandbox.status, SandboxStatus::Reviving);
    let lease = sandbox.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::ReviveSandbox);
    assert_eq!(lease.op_id, operation);
    let generation = sandbox.lifecycle.runtime_generation_high_water;
    assert_eq!(
        persisted.get_i64("runtime_generation").unwrap(),
        i64::try_from(generation).unwrap()
    );
    let source = fixture.parent.runtime.as_ref().unwrap();
    assert!(generation > source.provision_generation.unwrap());
    // The first admission's receipt pair lives on the parent; a repeat
    // receipt lives on its own event.
    let (accepted, event_seq) = if before.is_empty() {
        (receipt.accepted.clone(), receipt.event_seq)
    } else {
        let receipt = repeat_event_receipt(fixture).await;
        assert_eq!(receipt.expected_revision, expected_revision);
        (receipt.accepted, receipt.event_seq)
    };
    assert_eq!(accepted.operation_id, operation);
    assert_eq!(accepted.revision, expected_revision + 1);
    assert_eq!(log[before.len()].seq, event_seq);
    eprintln!(
        "partd-witness admitted operation={operation} revision={} event_seq={event_seq} generation={generation} lease={lease:?}",
        sandbox.revision
    );
    let child = store.get_agent(&fixture.child.id).await.unwrap().unwrap();
    assert_eq!(child.status, AgentStatus::Paused);
    assert!(child.conversation.active_turn.is_none());
    let history = store.agent_log(&fixture.child.id, 0, 25).await.unwrap();
    assert!(history
        .iter()
        .any(|row| matches!(row.kind, AgentLogKind::TurnInterrupted { turn_sequence: 3 })));
}

/// The raw receipt the repeat admission wrote on its own lifecycle event.
async fn repeat_event_receipt(fixture: &Fixture) -> RetainedSuspendedReopenReceipt {
    use futures_util::TryStreamExt as _;
    let filter = doc! {
        "sandbox_id": fixture.parent.id.as_str(),
        "retained_reopen_receipt": { "$exists": true },
    };
    let rows: Vec<Document> = fixture
        .store
        .sandbox_events
        .find(filter)
        .await
        .unwrap()
        .try_collect()
        .await
        .unwrap();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let mut envelope = rows[0]
        .get_document("retained_reopen_receipt")
        .unwrap()
        .clone();
    let seq = envelope.remove("lifecycle_event_seq").unwrap();
    let receipt = match mongodb::bson::deserialize_from_document(envelope).unwrap() {
        history::Receipt::Suspended(receipt) => receipt,
        history::Receipt::Idle(_) => panic!("repeat receipt must be suspended"),
    };
    assert_eq!(seq, Bson::Int64(i64::try_from(receipt.event_seq).unwrap()));
    receipt
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn first_suspended_admission_settles_a_legacy_agent_on_two_mib_workers() {
    record_environment("first");
    let setup = setup_runtime();
    let fixture = Arc::new(on(&setup, fixture("sbx_stack_first", true)));
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let entries = Entries::default();
    let store = fixture.store.clone();
    let router = recovery_router(&fixture, store, verifier(1), SUSPENDED, entries.clone());
    let address = serve(&workers, router);
    let (id, revision) = (fixture.parent.id.clone(), fixture.parent.revision);

    let (status, body) = on(
        &setup,
        post(address, id.clone(), revision, "stack-first", "first"),
    );
    assert_eq!(status, 202, "{body}");
    let scans = complete_legacy_scan(&capture, "first");
    let checked = fixture.clone();
    let first = body.clone();
    let committed = on(&setup, async move {
        admitted(&checked, &first, revision, &[]).await;
        row(&checked.store, &checked.parent.id).await
    });

    let replay = on(&setup, post(address, id, revision, "stack-first", "replay"));
    assert_eq!(replay, (202, body));
    let checked = fixture.clone();
    on(&setup, async move {
        assert_eq!(row(&checked.store, &checked.parent.id).await, committed);
        let events = checked.store.sandbox_events(&checked.parent.id, 0, 20);
        assert_eq!(events.await.unwrap().len(), 1);
        checked.client.database(&checked.name).drop().await.unwrap();
    });
    let entered = entries.lock().unwrap().clone();
    assert_eq!(entered.len(), 2);
    workers.verify(scans.into_iter().chain(entered));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn authorized_repeat_admission_settles_again_on_two_mib_workers() {
    record_environment("repeat");
    let setup = setup_runtime();
    // The original admission and its failed revival are fixture-only setup.
    let (fixture, original, later, persisted, before) = on(&setup, async {
        let fixture = fixture("sbx_stack_repeat", true).await;
        let parent = &fixture.parent;
        let service = RetainedReopenService::new(fixture.store.clone(), verifier(1), false)
            .with_suspended_admission(true);
        let owner = caller(parent.owner.clone());
        let original = service
            .request(&owner, &parent.id, parent.revision, "stack-original", true)
            .await
            .unwrap();
        save_failed_revival(&fixture.store, &parent.id).await;
        // As the suspended repeat selector does, the retained child is live
        // again, so the repeat takes the suspended path.
        let failed = fixture
            .store
            .get_sandbox(&parent.id)
            .await
            .unwrap()
            .unwrap();
        let generation = failed.runtime.unwrap().provision_generation.unwrap();
        let child = fixture.store.get_agent(&fixture.child.id).await.unwrap();
        set_live_child(&fixture.store, child.unwrap(), generation, true).await;
        let later = fixture.store.get_sandbox(&parent.id).await.unwrap();
        let persisted = row(&fixture.store, &parent.id).await;
        // The failed revival appended its own event after the admission.
        let before = fixture.store.sandbox_events(&parent.id, 0, 20).await;
        let before = before.unwrap();
        eprintln!("partd-witness pre-repeat events: {before:?}");
        let fixture = Arc::new(fixture);
        (fixture, original, later.unwrap(), persisted, before)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let entries = Entries::default();
    let repeat = Admission {
        repeat: true,
        ..SUSPENDED
    };
    let store = fixture.store.clone();
    let router = recovery_router(&fixture, store, verifier(1), repeat, entries.clone());
    let address = serve(&workers, router);
    let id = later.id.clone();

    let (status, body) = on(
        &setup,
        post(
            address,
            id.clone(),
            later.revision,
            "stack-repeat",
            "repeat",
        ),
    );
    assert_eq!(status, 202, "{body}");
    assert_ne!(body["operation_id"], original.operation_id.as_str());
    let scans = complete_legacy_scan(&capture, "repeat");
    let checked = fixture.clone();
    let reply = body.clone();
    let expected = original.clone();
    on(&setup, async move {
        admitted(&checked, &reply, later.revision, &before).await;
        // The original receipt pair on the parent is unchanged.
        let current = row(&checked.store, &checked.parent.id).await;
        for field in [FIELD, SUSPENDED_FIELD] {
            assert_eq!(current.get(field), persisted.get(field));
        }
        assert_eq!(pair(&current).unwrap().unwrap().accepted, expected);
    });
    let replay = on(
        &setup,
        post(address, id.clone(), later.revision, "stack-repeat", "r1"),
    );
    assert_eq!(replay, (202, body));
    let original_replay = on(
        &setup,
        post(address, id, fixture.parent.revision, "stack-original", "r0"),
    );
    assert_eq!(original_replay.0, 202);
    assert_eq!(
        original_replay.1["operation_id"],
        original.operation_id.as_str()
    );
    let checked = fixture.clone();
    on(&setup, async move {
        checked.client.database(&checked.name).drop().await.unwrap();
    });
    let entered = entries.lock().unwrap().clone();
    assert_eq!(entered.len(), 3);
    workers.verify(scans.into_iter().chain(entered));
}

#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn competing_consents_settle_once_on_two_mib_workers() {
    record_environment("consents");
    let setup = setup_runtime();
    // Two independent services and stores, as two Agent Manager replicas.
    let (fixture, other) = on(&setup, async {
        let fixture = fixture("sbx_stack_once", true).await;
        let other = MongoSandboxStore::open(&fixture.client, &fixture.name).await;
        let other = other.unwrap();
        other.install_sandbox_admission_routing_fixture().unwrap();
        (Arc::new(fixture), Arc::new(other))
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let entries = Entries::default();
    let verifier = verifier(2);
    let first = fixture.store.clone();
    let router = recovery_router(
        &fixture,
        first,
        verifier.clone(),
        SUSPENDED,
        entries.clone(),
    );
    let a_address = serve(&workers, router);
    let router = recovery_router(
        &fixture,
        other,
        verifier.clone(),
        SUSPENDED,
        entries.clone(),
    );
    let b_address = serve(&workers, router);
    let (id, revision) = (fixture.parent.id.clone(), fixture.parent.revision);

    let (a, b) = on(&setup, async move {
        tokio::join!(
            post(a_address, id.clone(), revision, "stack-consent-a", "a"),
            post(b_address, id, revision, "stack-consent-b", "b"),
        )
    });
    let (winner, label) = match (&a, &b) {
        ((202, _), (409, _)) => (a.1.clone(), "a"),
        ((409, _), (202, _)) => (b.1.clone(), "b"),
        other => panic!("exactly one consent must commit: {other:?}"),
    };
    assert_eq!(verifier.calls.load(Ordering::SeqCst), 2);
    let scans = complete_legacy_scan(&capture, label);
    let checked = fixture.clone();
    on(&setup, async move {
        admitted(&checked, &winner, revision, &[]).await;
        checked.client.database(&checked.name).drop().await.unwrap();
    });
    let entered = entries.lock().unwrap().clone();
    assert_eq!(entered.len(), 2);
    workers.verify(scans.into_iter().chain(entered));
}

/// Comparator outside B1–B4: the idle retained reopening through the same
/// handler, with its own transaction view.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn idle_admission_comparator_on_two_mib_workers() {
    record_environment("idle");
    let setup = setup_runtime();
    let fixture = Arc::new(on(&setup, fixture("sbx_stack_idle", false)));
    let _capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let entries = Entries::default();
    let idle = Admission {
        idle: true,
        suspended: false,
        repeat: false,
    };
    let store = fixture.store.clone();
    let router = recovery_router(&fixture, store, Arc::new(IdleProof), idle, entries.clone());
    let address = serve(&workers, router);
    let (id, revision) = (fixture.parent.id.clone(), fixture.parent.revision);

    let (status, body) = on(&setup, post(address, id, revision, "stack-idle", "idle"));
    assert_eq!(status, 202, "{body}");
    let checked = fixture.clone();
    on(&setup, async move {
        let persisted = row(&checked.store, &checked.parent.id).await;
        let receipt = transaction::read_receipt(&persisted).unwrap().unwrap();
        assert_eq!(receipt.accepted.operation_id, body["operation_id"]);
        assert_eq!(body["revision"], revision + 1);
        let sandbox = checked.store.get_sandbox(&checked.parent.id).await.unwrap();
        let lease = sandbox.unwrap().operation_lease().cloned().unwrap();
        assert_eq!(lease.op_id, receipt.accepted.operation_id);
        let events = checked.store.sandbox_events(&checked.parent.id, 0, 20);
        assert_eq!(events.await.unwrap().len(), 1);
        checked.client.database(&checked.name).drop().await.unwrap();
    });
    let entered = entries.lock().unwrap().clone();
    assert_eq!(entered.len(), 1);
    workers.verify(entered);
}

struct RecordedProof(SandboxUnpublishedRecoveryProof);

#[async_trait::async_trait]
impl SandboxUnpublishedRecoveryVerifier for RecordedProof {
    async fn verify(
        &self,
        snapshot: &SandboxUnpublishedRecoverySnapshot,
    ) -> Result<SandboxUnpublishedRecoveryProof, SandboxStoreError> {
        assert_eq!(snapshot.sandbox.id, self.0.sandbox_id);
        Ok(self.0.clone())
    }
}

/// Independent of B1–B4: the reconciler's automatic unpublished recovery,
/// with the same service call and deadline as
/// `sandbox/reconciliation_recovery.rs`, in a worker task.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn unpublished_runtime_update_recovery_on_two_mib_workers() {
    record_environment("runtime-update");
    let setup = setup_runtime();
    let (client, name, store, request) = on(&setup, async {
        let (client, name, store) = database().await;
        let request = crate::store::sandbox_unpublished_recovery::mongo_integration_tests::fixture(
            &store,
            "sbx_stack_update",
        )
        .await;
        (client, name, Arc::new(store), request)
    });
    let capture = Capture::install();
    let workers = Workers::new(TWO_MIB);
    let service = SandboxRuntimeUpdateService::new(store.clone(), "image-v1".into())
        .with_unpublished_recovery(Arc::new(RecordedProof(request.proof.clone())));
    let id = request.snapshot.sandbox.id.clone();
    let recovered = on(&workers.runtime, async move {
        let entry = site();
        eprintln!("partd-witness runtime-update entry: {entry:?}");
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        let outcome =
            tokio::time::timeout_at(deadline, service.recover_failed_unpublished(&id)).await;
        (entry, outcome)
    });
    let (entry, outcome) = recovered;
    let recovered = outcome
        .expect("recovery deadline")
        .expect("automatic unpublished recovery admits");
    let mut sites = vec![("entry".to_owned(), entry)];
    for (stage, reason) in [("Snapshot", "Success"), ("Admission", "Success")] {
        let found = capture.matching(RECOVERY_STAGE, &[("stage", stage), ("reason", reason)]);
        assert!(!found.is_empty(), "{stage}");
        for marker in found {
            eprintln!("partd-witness stage {stage}: {marker:?}");
            sites.push((format!("{stage} stage"), marker.site));
        }
    }
    on(&setup, async move {
        let original = &request.snapshot.sandbox;
        assert_eq!(recovered.id, original.id);
        assert_eq!(recovered.lifecycle.home, original.lifecycle.home);
        assert_eq!(
            recovered.lifecycle.suspended_runtime.as_deref(),
            original.runtime.as_ref()
        );
        assert!(recovered.revision > original.revision);
        assert_eq!(
            store.get_sandbox(&original.id).await.unwrap(),
            Some(recovered.clone())
        );
        let agent = &request.snapshot.agents[0];
        assert_eq!(
            store.get_agent(&agent.id).await.unwrap().as_ref(),
            Some(agent)
        );
        let events = store.sandbox_events(&original.id, 0, 20).await.unwrap();
        assert_eq!(events.len(), 1);
        eprintln!(
            "partd-witness runtime-update recovered revision={} status={:?} lease={:?} event={:?}",
            recovered.revision,
            recovered.status,
            recovered.operation_lease(),
            events[0]
        );
        client.database(&name).drop().await.unwrap();
    });
    workers.verify(sites);
}
