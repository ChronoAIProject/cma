//! Production retirement and erasure finality test
//! `retired_and_erasure_require_settled_debts_and_physical_finality` on Tokio
//! workers with a requested stack of 2 MiB. The selector's fixtures, fixture
//! faults and readbacks run on the large-stack setup runtime. Each measured
//! phase spawns one shipped entry on the workers: the owner retirement seal
//! `retire_owner_sandbox`, the scheduler's routed sweep body around
//! `SandboxWorker::run_due_in`, the sweep's publication entry
//! `resume_retirement`, and the removal eligibility read that purge and
//! account erasure perform. The MongoDB driver reports the first command
//! of each transaction in its caller's span. The seal's outbox wake also
//! records the thread that polled it.
use super::super::super::retirement_retry_tests::mongo_with_options;
use super::*;
use crate::agent_manager::shard_router::{DispatchFixture, DispatchRouting};
use crate::dependency_test_support::worker_stack::{
    on, on_workers, record_environment, setup_runtime, site, Capture, Site, Workers, TWO_MIB,
};
use crate::sandbox::native_retire::{
    retirement_time, RetireTarget, RetirementPublication, RetirementReceipt,
};
use crate::sandbox::worker::{retirement::resume_retirement, SandboxWorker};
use crate::store::MongoSandboxStore;
use futures_util::future::BoxFuture;
use layer2_core::diagnostic_context::DiagnosticContext;
use layer2_core::rfc3339_at;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use layer2_core::{SandboxId, SubjectId};
use mongodb::bson::Bson;
use mongodb::event::{command::CommandEvent, EventHandler};
use std::collections::BTreeSet;
use std::future::Future;
use tracing::Instrument as _;

/// The sealed-retirement worker's policy retention (`sealed_retirement_worker`).
const RETENTION: Duration = Duration::from_secs(60);
const TRANSACTION_STARTED: &str = "first transaction command";

type Wakes = Arc<Mutex<Vec<Wake>>>;

/// One production outbox wake, recorded on the thread that polled the seal.
#[derive(Clone, Debug)]
struct Wake {
    id: SandboxId,
    outcome: RetirementOutcome,
    site: Site,
}

/// An owned retirement target, so each measured task borrows its own copy.
#[derive(Clone, Debug)]
struct OwnedTarget {
    sandbox_id: SandboxId,
    owner: SubjectId,
    op_id: String,
    write_fence: u64,
}

impl OwnedTarget {
    fn new(parent: &Sandbox, receipt: &RetirementReceipt) -> Self {
        Self {
            sandbox_id: parent.id.clone(),
            owner: parent.owner.clone(),
            op_id: receipt.op_id.clone(),
            write_fence: receipt.op_fence,
        }
    }

    fn view(&self) -> RetireTarget<'_> {
        RetireTarget {
            sandbox_id: &self.sandbox_id,
            owner: &self.owner,
            op_id: &self.op_id,
            write_fence: self.write_fence,
        }
    }

    fn filter(&self) -> Document {
        doc! { "_id": self.sandbox_id.as_str() }
    }
}

struct Witness {
    setup: tokio::runtime::Runtime,
    workers: Workers,
    capture: Capture,
    database: mongodb::Database,
    store: Arc<MongoSandboxStore>,
    worker: Arc<SandboxWorker>,
    routing: DispatchRouting,
    wakes: Wakes,
    labels: BTreeSet<&'static str>,
    sites: Vec<(String, Site)>,
}

impl Witness {
    /// The selector's store, an owner-retirement manager identity and the
    /// sealed-retirement worker the composition installs.
    fn open(name: &str) -> Self {
        record_environment(name);
        let setup = setup_runtime();
        let (database, store, worker, routing) = on(&setup, async {
            let (database, store) = mongo_with_options(|options| {
                options.command_event_handler = Some(EventHandler::callback(|event| {
                    let CommandEvent::Started(event) = event else {
                        return;
                    };
                    if matches!(event.command.get_bool("startTransaction"), Ok(true)) {
                        tracing::debug!(command = %event.command_name, "{TRANSACTION_STARTED}");
                    }
                }));
            })
            .await;
            let store = Arc::new(store.enable_agent_ownership(MEMBER.into()).await.unwrap());
            let worker = crate::sandbox::sealed_retirement_worker(Arc::clone(&store)).await;
            (database, store, worker, DispatchRouting::fixture())
        });
        let capture = Capture::install();
        Self {
            setup,
            workers: Workers::new(TWO_MIB),
            capture,
            database,
            store,
            worker,
            routing,
            wakes: Wakes::default(),
            labels: BTreeSet::new(),
            sites: Vec::new(),
        }
    }

    fn on_setup<T: Send + 'static>(&self, future: impl Future<Output = T> + Send + 'static) -> T {
        on(&self.setup, future)
    }

    /// Runs one production entry as a task on the measured workers. Its
    /// entry site and every production transaction it opened are witnesses.
    fn run<T: Send + 'static>(
        &mut self,
        label: &'static str,
        future: impl Future<Output = T> + Send + 'static,
    ) -> T {
        assert!(self.labels.insert(label), "duplicate witness phase {label}");
        let span = tracing::info_span!("worker-stack", witness = label);
        let (value, entry) = on_workers(&self.workers, label, Box::pin(future.instrument(span)));
        self.sites.push(entry);
        let markers: Vec<_> = self
            .capture
            .matching(TRANSACTION_STARTED, &[])
            .into_iter()
            .filter(|marker| marker.label.as_deref() == Some(label))
            .collect();
        assert!(
            !markers.is_empty(),
            "no production transaction marker in {label}"
        );
        for marker in markers {
            eprintln!("worker-stack marker {label}: {marker:?}");
            self.sites
                .push((format!("{label}: {TRANSACTION_STARTED}"), marker.site));
        }
        value
    }

    /// The shipped owner retirement entry (`native_retirement_action.rs`),
    /// which seals through `seal_retirement_with_wake`.
    fn retire(
        &mut self,
        label: &'static str,
        parent: &Sandbox,
        now_ms: i64,
    ) -> Result<Sandbox, SandboxStoreError> {
        let (store, parent, wakes) = (
            Arc::clone(&self.store),
            parent.clone(),
            Arc::clone(&self.wakes),
        );
        let requested_at = rfc3339_at(at(now_ms));
        let before = self.wakes.lock().unwrap().len();
        let retired = self.run(label, async move {
            store
                .retire_owner_sandbox(&parent, &requested_at, move |id, outcome| {
                    wakes.lock().unwrap().push(Wake {
                        id: id.clone(),
                        outcome: outcome.clone(),
                        site: site(),
                    });
                })
                .await
        });
        match &retired {
            Ok(sandbox) => eprintln!(
                "worker-stack {label}: status={:?} revision={} lease={:?}",
                sandbox.status,
                sandbox.revision,
                sandbox.operation_lease()
            ),
            Err(error) => eprintln!("worker-stack {label}: {error}"),
        }
        for wake in &self.wakes.lock().unwrap()[before..] {
            eprintln!("worker-stack wake {label}: {wake:?}");
            self.sites
                .push((format!("{label}: outbox wake"), wake.site.clone()));
        }
        retired
    }

    /// The scheduler's sweep task body (`scheduler.rs`), built inside the
    /// task as the scheduler builds it.
    fn sweep(&mut self, label: &'static str, now_ms: i64) -> Result<usize, SandboxStoreError> {
        let (worker, routing, now) = (Arc::clone(&self.worker), self.routing.clone(), at(now_ms));
        let swept = self.run(label, async move {
            DiagnosticContext::background("sandbox_scheduler")
                .scope(routed_sweep(&worker, &routing, now))
                .await
        });
        eprintln!("worker-stack {label}: {swept:?}");
        swept
    }

    /// The publication entry the sealed-retirement sweep calls for a row it
    /// discovered with this target.
    fn publish(
        &mut self,
        label: &'static str,
        target: &OwnedTarget,
        now_ms: i64,
    ) -> Result<RetirementPublication, SandboxStoreError> {
        let (store, target) = (Arc::clone(&self.store), target.clone());
        let published = self.run(label, async move {
            resume_retirement(&store, &target.view(), now_ms, RETENTION).await
        });
        eprintln!("worker-stack {label}: {published:?}");
        published
    }

    /// `retirement_allows_removal`, the eligibility read of purge and account
    /// erasure, in its retirement transaction.
    fn removal(
        &mut self,
        label: &'static str,
        target: &OwnedTarget,
        retention_now: &[Option<&str>],
    ) -> Vec<Result<bool, SandboxStoreError>> {
        let (store, target) = (Arc::clone(&self.store), target.clone());
        let instants: Vec<Option<String>> = retention_now
            .iter()
            .map(|now| now.map(str::to_owned))
            .collect();
        let results = self.run(label, async move {
            let mut results = Vec::with_capacity(instants.len());
            for now in &instants {
                results.push(
                    store
                        .check_retirement_removal(&target.view(), now.as_deref())
                        .await,
                );
            }
            results
        });
        eprintln!("worker-stack {label}: {results:?}");
        results
    }

    /// The sweep, the publication and the eligibility read all keep a
    /// sealed parent retiring without a purge deadline.
    fn blocked(
        &mut self,
        [sweep, publication, removal]: [&'static str; 3],
        target: &OwnedTarget,
        now_ms: i64,
    ) {
        assert_eq!(self.sweep(sweep, now_ms).unwrap(), 0);
        assert_eq!(
            self.publish(publication, target, now_ms).unwrap(),
            RetirementPublication::Pending
        );
        assert_eq!(oks(self.removal(removal, target, &[None])), [false]);
        let row = self.row(&target.filter());
        assert_eq!(row.get_str("status").unwrap(), "retiring");
        assert!(row
            .get("purge_after")
            .is_none_or(|value| *value == Bson::Null));
    }

    fn wakes(&self) -> Vec<Wake> {
        self.wakes.lock().unwrap().clone()
    }

    fn collection(&self, name: &str) -> mongodb::Collection<Document> {
        self.database.collection(name)
    }

    fn row(&self, filter: &Document) -> Document {
        let (rows, filter) = (self.collection("sandboxes"), filter.clone());
        self.on_setup(async move { rows.find_one(filter).await.unwrap().unwrap() })
    }

    fn update(&self, filter: &Document, update: Document) {
        let (rows, filter) = (self.collection("sandboxes"), filter.clone());
        let matched = self
            .on_setup(async move { rows.update_one(filter, update).await.unwrap().matched_count });
        assert_eq!(matched, 1);
    }

    fn stored(&self, id: &SandboxId) -> Sandbox {
        let (store, id) = (Arc::clone(&self.store), id.clone());
        self.on_setup(async move { store.get_sandbox(&id).await.unwrap().unwrap() })
    }

    fn server_time(&self) -> i64 {
        let database = self.database.clone();
        self.on_setup(async move { server_time(&database).await })
    }

    fn finish(self) {
        let Self {
            setup,
            workers,
            database,
            store,
            worker,
            sites,
            ..
        } = self;
        on(&setup, async move {
            drop((store, worker));
            database.drop().await.unwrap();
        });
        eprintln!("worker-stack verifying {} sites", sites.len());
        workers.verify(sites);
    }
}

/// `RoutedSweep::run_due` (`scheduler.rs`): the async-trait future the
/// scheduler awaits under its diagnostic context, boxed as the trait boxes it.
fn routed_sweep<'a>(
    worker: &'a SandboxWorker,
    routing: &'a DispatchRouting,
    now: SystemTime,
) -> BoxFuture<'a, Result<usize, SandboxStoreError>> {
    Box::pin(async move {
        let _priority = crate::background::shared().foreground();
        worker.run_due_in(now, routing).await
    })
}

fn at(ms: i64) -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_millis(u64::try_from(ms).unwrap())
}

fn oks(results: Vec<Result<bool, SandboxStoreError>>) -> Vec<bool> {
    results.into_iter().map(Result::unwrap).collect()
}

async fn server_time(database: &mongodb::Database) -> i64 {
    database
        .run_command(doc! { "hello": 1 })
        .await
        .unwrap()
        .get_datetime("localTime")
        .unwrap()
        .timestamp_millis()
}

fn sealed_receipt(wakes: &[Wake], parent: &Sandbox) -> RetirementReceipt {
    let [wake] = wakes else {
        panic!("expected exactly one seal wake: {wakes:?}");
    };
    assert_eq!(wake.id, parent.id);
    let RetirementOutcome::Sealed(receipt) = &wake.outcome else {
        panic!("expected a fresh seal: {wake:?}");
    };
    assert_eq!(
        (&receipt.sandbox_id, &receipt.owner),
        (&parent.id, &parent.owner)
    );
    receipt.clone()
}

/// The selector's distinct-Home parent (`exercise_distinct_home_finality`):
/// an unbound native reservation for the current Home and a confirmed
/// superseded Home, so the seal owes one shared release debt for both.
async fn distinct_home_parent() -> Sandbox {
    use layer2_core::sandbox::{SandboxHome, SandboxNativePool, SandboxSupersededHome};

    let mut sandbox = Fixture::new().await.harness.create().await;
    let old = confirmed_home(&sandbox.id, "fixture-superseded");
    let policy = doc! {"mode": "native_vct_full_home_v2", "storage_class": "fixture-storage", "capacity_gib": 1};
    let reservation: layer3_adapter::agent_sandbox::NativePoolClaimRequest =
        mongodb::bson::deserialize_from_document(doc! {
            "home": {"sandbox_id": sandbox.id.as_str(), "volume_id": "fixture-current", "policy": &policy},
            "runtime_generation": 1_i64,
            "pool": {
                "name": "fixture-pool", "uid": "pool-uid", "template_name": "fixture-template",
                "template_uid": "template-uid", "config_sha256": "c".repeat(64),
                "spec": {"image": {"uri": format!("example.invalid/runtime@sha256:{}", "a".repeat(64)),
                    "labels": {
                        "dev.chrono.cma.runtime-contract": layer3_adapter::RUNTIME_CONTRACT_VERSION.to_string(),
                        "dev.chrono.cma.runtime-bootstrap": layer3_adapter::runtime_versions::RUNTIME_BOOTSTRAP_VERSION_LABEL,
                        "dev.chrono.cma.home-layout": layer3_adapter::runtime_versions::RUNTIME_HOME_LAYOUT_VERSION,
                    }}, "cpu_millis": 1, "memory_mib": 1, "home": &policy},
                "pod_policy": {"service_account": "fixture-runtime", "image_pull_secrets": []},
            },
        })
        .unwrap();
    sandbox.lifecycle.home = Some(Box::new(SandboxHome {
        request: reservation.home.clone(),
        receipt: None,
        released: false,
        native_pool: Some(Box::new(SandboxNativePool {
            request: reservation,
            claim: None,
            cleanup: None,
            cleaned: false,
        })),
    }));
    sandbox.lifecycle.runtime_generation_high_water = 1;
    sandbox
        .lifecycle
        .superseded_homes
        .push(SandboxSupersededHome {
            restore_id: "fixture-restore".into(),
            home_identity: old.attachment().unwrap().identity().unwrap(),
            home: old,
            source_generation: 1,
            superseded_at: sandbox.created_at.clone(),
        });
    sandbox
}

/// Shared-Home finality: a missing or mismatched no-effect Home proof keeps
/// the sweep and its publication Pending, a takeover fences the discovered
/// target, and the successor sweep publishes Retired with the original slot
/// release and a retention-gated, consistency-checked removal eligibility.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn shared_home_finality_on_two_mib_workers() {
    let mut w = Witness::open("finality-shared-home");
    let store = Arc::clone(&w.store);
    let parent = w.on_setup(async move {
        let parent = Fixture::new().await.harness.create().await;
        store.create_sandbox(parent.clone()).await.unwrap();
        parent
    });

    let sealed = w.retire("seal", &parent, NOW).unwrap();
    let receipt = sealed_receipt(&w.wakes(), &parent);
    assert_eq!(sealed.status, SandboxStatus::Retiring);
    assert!(sealed.purge_after.is_none());
    let lease = sealed.operation_lease().unwrap();
    assert_eq!(lease.op_kind, MajorOpKind::RetireSandbox);
    assert_eq!(
        (lease.op_id.as_str(), lease.op_fence),
        (receipt.op_id.as_str(), receipt.op_fence)
    );
    let target = OwnedTarget::new(&parent, &receipt);
    let filter = target.filter();
    assert_eq!(
        oks(w.removal("eligibility after seal", &target, &[None])),
        [false]
    );

    let row = w.row(&filter);
    let slot_release = row
        .get_document("owner_slot_release_origin")
        .unwrap()
        .clone();
    let proofs = row
        .get_array("retirement_no_effect_proofs")
        .unwrap()
        .clone();
    let unrelated = proofs
        .iter()
        .filter(|proof| {
            proof.as_document().unwrap().get_str("kind").unwrap() != "home_storage_release"
        })
        .cloned()
        .collect::<Vec<_>>();
    w.update(
        &filter,
        doc! { "$set": { "retirement_no_effect_proofs": unrelated } },
    );
    w.blocked(
        [
            "missing home proof: sweep",
            "missing home proof: publication",
            "missing home proof: eligibility",
        ],
        &target,
        NOW,
    );

    let mut mismatched = proofs.clone();
    let home_proof = mismatched
        .iter_mut()
        .find_map(|value| match value {
            Bson::Document(proof) if proof.get_str("kind").unwrap() == "home_storage_release" => {
                Some(proof)
            }
            _ => None,
        })
        .unwrap();
    home_proof.insert("origin_fence", i64::try_from(receipt.op_fence).unwrap() + 1);
    w.update(
        &filter,
        doc! { "$set": { "retirement_no_effect_proofs": mismatched } },
    );
    w.blocked(
        [
            "mismatched home proof: sweep",
            "mismatched home proof: publication",
            "mismatched home proof: eligibility",
        ],
        &target,
        NOW,
    );

    let predecessor: ActiveOpLease =
        mongodb::bson::deserialize_from_document(row.get_document("op_lease").unwrap().clone())
            .unwrap();
    let successor = predecessor
        .take_over("replacement-manager".into(), NOW + 5_000)
        .unwrap();
    w.update(
        &filter,
        doc! { "$set": {
            "retirement_no_effect_proofs": proofs,
            "op_lease": mongodb::bson::serialize_to_document(&successor).unwrap(),
        }},
    );
    assert_eq!(
        w.publish("stale fence after takeover", &target, NOW)
            .unwrap(),
        RetirementPublication::StaleFence
    );
    let replayed = w
        .retire("seal replay after takeover", &parent, NOW)
        .unwrap();
    assert_eq!(replayed.status, SandboxStatus::Retiring);
    let wakes = w.wakes();
    assert_eq!(wakes.len(), 2);
    assert_eq!(wakes[1].id, parent.id);
    assert_eq!(
        wakes[1].outcome,
        RetirementOutcome::Replayed(receipt.clone())
    );
    let target = OwnedTarget {
        write_fence: successor.op_fence,
        ..target
    };

    assert_eq!(w.sweep("successor sweep publishes", NOW).unwrap(), 1);
    let row = w.row(&filter);
    assert_eq!(row.get_str("status").unwrap(), "retired");
    assert_eq!(
        row.get_document("owner_slot_release_origin").unwrap(),
        &slot_release
    );
    let deadline = row.get_str("purge_after").unwrap().to_owned();
    assert_eq!(deadline, retirement_time(NOW, RETENTION).unwrap());
    let retired_at = row.get_str("retired_at").unwrap().to_owned();
    let retired = w.stored(&parent.id);
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert_eq!(retired.purge_after.as_deref(), Some(deadline.as_str()));

    assert_eq!(
        oks(w.removal("eligibility after retirement", &target, &[None])),
        [true]
    );
    w.update(
        &filter,
        doc! { "$set": { "retired_at": "1970-01-01T00:00:00Z" } },
    );
    for result in w.removal(
        "eligibility with an inconsistent retirement time",
        &target,
        &[None, Some(deadline.as_str())],
    ) {
        assert!(
            matches!(result, Err(SandboxStoreError::Corrupt(_))),
            "{result:?}"
        );
    }
    w.update(
        &filter,
        doc! { "$set": { "retired_at": retired_at.as_str() } },
    );
    let mut instants = w.removal(
        "eligibility at retention instants",
        &target,
        &[
            None,
            Some("1970-01-01T00:00:00Z"),
            Some(deadline.as_str()),
            Some("2027-01-15T09:00:59.999+01:00"),
            Some("2027-01-15T09:01:00+01:00"),
            Some("2027-01-15T07:01:00.001-01:00"),
            Some("invalid"),
        ],
    );
    assert!(instants.pop().unwrap().is_err());
    assert_eq!(oks(instants), [true, false, true, false, true, true]);

    let terminal = w
        .retire("terminal seal replay", &parent, NOW + 50_000)
        .unwrap();
    assert_eq!(terminal.status, SandboxStatus::Retired);
    assert_eq!(terminal.purge_after.as_deref(), Some(deadline.as_str()));
    assert_eq!(
        w.wakes().len(),
        2,
        "terminal retirement replay must leave the outbox unwoken"
    );
    assert_eq!(
        w.publish("terminal publication replay", &target, NOW + 50_000)
            .unwrap(),
        RetirementPublication::Retired {
            purge_after: deadline
        }
    );
    assert_eq!(w.row(&filter), row);
    w.finish();
}

/// Distinct-Home finality: a pending, missing, dead-lettered or partially
/// proved shared Home release debt keeps the sweep and its publication
/// Pending. Only the settled debt publishes Retired, and removal eligibility
/// follows the recorded Home group finality.
#[test]
#[ignore = "requires CHRONO_TEST_MONGODB_URI pointing at a disposable replica set"]
fn settled_debt_finality_on_two_mib_workers() {
    use crate::store::outbox_debts::{
        AttemptError, AttemptResult, ClaimOutcome, DebtPayload, HomeReleaseFinality,
        HomeReleaseTarget,
    };

    let mut w = Witness::open("finality-distinct-home");
    let store = Arc::clone(&w.store);
    let parent = w.on_setup(async move {
        let parent = distinct_home_parent().await;
        store.create_sandbox(parent.clone()).await.unwrap();
        parent
    });
    let admitted_at = w.server_time();
    assert_eq!(
        w.retire("distinct-home seal", &parent, admitted_at)
            .unwrap()
            .status,
        SandboxStatus::Retiring
    );
    let receipt = sealed_receipt(&w.wakes(), &parent);
    let target = OwnedTarget::new(&parent, &receipt);
    let shard = layer2_core::sandbox_shard_id(parent.id.as_str());
    let store = Arc::clone(&w.store);
    let candidate = w.on_setup(async move {
        let mut due = store
            .outbox_debts()
            .due_in(&[shard], admitted_at, 10)
            .await
            .unwrap();
        assert_eq!(due.len(), 1);
        due.pop().unwrap()
    });
    let DebtPayload::HomeGroup(targets) = &candidate.payload else {
        panic!("expected one shared debt with both original home targets");
    };
    assert_eq!(targets.len(), 2);
    assert!(targets
        .iter()
        .any(|release| matches!(release, HomeReleaseTarget::Confirmed(_))));
    assert!(targets
        .iter()
        .any(|release| matches!(release, HomeReleaseTarget::Reservation(_))));
    let finality: Vec<_> = targets
        .iter()
        .cloned()
        .enumerate()
        .map(|(index, release)| {
            let observed = match &release {
                HomeReleaseTarget::Confirmed(_) | HomeReleaseTarget::Dispatched(_) => None,
                HomeReleaseTarget::Reservation(cleanup) => Some(cleanup.as_ref().clone()),
            };
            HomeReleaseFinality {
                dispatched: None,
                target: release,
                evidence_id: format!("fixture-home-absence-{index}"),
                observed,
            }
        })
        .collect();

    let debts = w.collection("outbox_debts");
    let debt = doc! { "_id": &candidate.debt_key };
    let read_debt = |w: &Witness| {
        let (debts, debt) = (debts.clone(), debt.clone());
        w.on_setup(async move { debts.find_one(debt).await.unwrap().unwrap() })
    };
    let replace_debt = |w: &Witness, row: &Document| {
        let (debts, debt, row) = (debts.clone(), debt.clone(), row.clone());
        let matched =
            w.on_setup(async move { debts.replace_one(debt, row).await.unwrap().matched_count });
        assert_eq!(matched, 1);
    };
    let claim_home = |w: &Witness, member: &'static str| {
        let (store, database, candidate) =
            (Arc::clone(&w.store), w.database.clone(), candidate.clone());
        w.on_setup(async move {
            let now = server_time(&database).await;
            let writer = store.outbox_debts();
            let ClaimOutcome::Claimed(claim) = writer
                .claim_in(&candidate, member, now, now + 60_000)
                .await
                .unwrap()
            else {
                panic!("expected a payable home debt");
            };
            (claim, now)
        })
    };

    let pending = read_debt(&w);
    assert_eq!(pending.get_str("status").unwrap(), "pending");
    let now = w.server_time();
    w.blocked(
        [
            "pending debt: sweep",
            "pending debt: publication",
            "pending debt: eligibility",
        ],
        &target,
        now,
    );

    let deleted = w.on_setup({
        let (debts, debt) = (debts.clone(), debt.clone());
        async move { debts.delete_one(debt).await.unwrap().deleted_count }
    });
    assert_eq!(deleted, 1);
    let now = w.server_time();
    w.blocked(
        [
            "missing debt: sweep",
            "missing debt: publication",
            "missing debt: eligibility",
        ],
        &target,
        now,
    );
    w.on_setup({
        let (debts, pending) = (debts.clone(), pending.clone());
        async move {
            debts.insert_one(pending).await.unwrap();
        }
    });

    let (claim, failed_at) = claim_home(&w, "fixture-proof-unavailable");
    w.on_setup({
        let store = Arc::clone(&w.store);
        async move {
            store
                .outbox_debts()
                .finish_claim(
                    &claim,
                    AttemptResult::DeadLetter {
                        error: AttemptError::ProofUnavailable,
                    },
                    failed_at,
                )
                .await
                .unwrap();
        }
    });
    assert_eq!(read_debt(&w).get_str("status").unwrap(), "dead_letter");
    let now = w.server_time();
    w.blocked(
        [
            "dead-letter debt: sweep",
            "dead-letter debt: publication",
            "dead-letter debt: eligibility",
        ],
        &target,
        now,
    );

    // Restore the exact fixture row to exercise qualified settlement independently.
    replace_debt(&w, &pending);
    let (claim, claimed_at) = claim_home(&w, "fixture-proof-available");
    let partial = finality[..1].to_vec();
    let claim = w.on_setup({
        let store = Arc::clone(&w.store);
        async move {
            let refused = store
                .outbox_debts()
                .finish_claim(
                    &claim,
                    AttemptResult::HomeGroupSettled { finality: partial },
                    claimed_at,
                )
                .await;
            assert!(refused.is_err());
            claim
        }
    });
    let now = w.server_time();
    w.blocked(
        [
            "partial home finality: sweep",
            "partial home finality: publication",
            "partial home finality: eligibility",
        ],
        &target,
        now,
    );
    w.on_setup({
        let store = Arc::clone(&w.store);
        async move {
            store
                .outbox_debts()
                .finish_claim(
                    &claim,
                    AttemptResult::HomeGroupSettled { finality },
                    claimed_at,
                )
                .await
                .unwrap();
        }
    });

    let now = w.server_time();
    assert_eq!(w.sweep("settled debt sweep publishes", now).unwrap(), 1);
    let filter = target.filter();
    assert_eq!(w.row(&filter).get_str("status").unwrap(), "retired");
    let retired = w.stored(&parent.id);
    assert_eq!(retired.status, SandboxStatus::Retired);
    assert!(retired.purge_after.is_some());
    assert_eq!(
        oks(w.removal("settled debt: eligibility", &target, &[None])),
        [true]
    );
    let original = read_debt(&w);
    w.on_setup({
        let (debts, debt) = (debts.clone(), debt.clone());
        async move {
            debts
                .update_one(
                    debt,
                    doc! { "$unset": { "settlement.home_group_finality": "" } },
                )
                .await
                .unwrap();
        }
    });
    assert_eq!(
        oks(w.removal("missing home finality: eligibility", &target, &[None])),
        [false]
    );
    replace_debt(&w, &original);
    assert_eq!(
        oks(w.removal("restored home finality: eligibility", &target, &[None])),
        [true]
    );
    w.finish();
}
