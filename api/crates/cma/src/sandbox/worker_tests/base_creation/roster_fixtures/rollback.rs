//! Terminal and fenced rollback of a refused pinned Create, compared with
//! the original operation.
use super::super::public_pause::assert_public_pause_refused;
use super::{now_ms, observe_withheld, PinnedCreate};
use crate::sandbox::worker::fenced_timeout::{constructed, Confirmed, RollbackCause};
use crate::sandbox::worker::native_create::{CommittedCreateRollback, SettledCreateRollbackDigest};
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;
use futures_util::TryStreamExt;
use layer2_core::sandbox::lifecycle::{ActiveOpLease, OpExecPhase};
use layer2_core::sandbox::store::{SandboxEventStore, SandboxStoreError};
use layer2_core::sandbox::{SandboxEvent, SandboxEventKind, SandboxStatus};
use mongodb::bson::{doc, Document};
use mongodb::options::ReadConcern;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

/// The Create failed closed under its original operation: the durable
/// terminal keeps that operation's identity and fence, records the failure
/// class of `cause` in exactly one Failed event, never an Active publication,
/// and the public boundary refuses Pause.
pub(in super::super) async fn assert_failed_create(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    cause: RollbackCause,
    committed: CommittedRollback,
) {
    let failed = fixture.stored(&create.sandbox.id).await;
    assert_eq!(failed.status, SandboxStatus::Failed, "{failed:?}");
    assert!(failed.in_flight_operation().is_none(), "{failed:?}");
    let class = match cause {
        RollbackCause::Deadline => "sandbox_create_timeout",
        RollbackCause::EffectRefused => "sandbox_create_refused",
        RollbackCause::CreateCredentialExpiry => "terminal_security",
    };
    let failure = failed.failure.clone().unwrap();
    assert_eq!(failure.class, class, "{failed:?}");
    let row = parent_row(fixture, create).await;
    let receipt = row.get_document("op_lease").unwrap().clone();
    let receipt: ActiveOpLease = mongodb::bson::deserialize_from_document(receipt).unwrap();
    assert_same_operation(&receipt, &create.operation);
    // The committed Phase R terminal: its fence, phase, cause and proof.
    let terminal = row.get_document("op_terminal_result").unwrap();
    let fence = i64::try_from(receipt.op_fence).unwrap();
    assert_eq!(terminal.get_i64("op_fence").ok(), Some(fence), "{row:?}");
    let phase = mongodb::bson::serialize_to_bson(&OpExecPhase::FencingRollback).unwrap();
    assert_eq!(row.get("op_committed_phase"), Some(&phase), "{row:?}");
    let recorded = mongodb::bson::serialize_to_bson(&cause).unwrap();
    assert_eq!(row.get("op_rollback_cause"), Some(&recorded), "{row:?}");
    assert!(row.contains_key("op_rollback_proof"), "{row:?}");
    // Raw settled work: no retry schedule, attempt or ordinary work lease.
    for transient in ["op_retry_at_ms", "op_attempt"] {
        assert!(!row.contains_key(transient), "{transient}: {row:?}");
    }
    assert_eq!(row.get_bool("work_pending").ok(), Some(false), "{row:?}");
    let expires = row.get("work_lease_expires_at");
    assert_eq!(expires, Some(&mongodb::bson::Bson::Null), "{row:?}");
    let work = row.get_document("record").unwrap().get_document("work");
    assert!(!work.unwrap().contains_key("lease"), "{row:?}");
    assert!(failed.work.lease.is_none() && failed.work.attempts == 0);
    let events = fixture
        .store
        .sandbox_events(&failed.id, 0, 200)
        .await
        .unwrap();
    let recorded = events.iter().filter(|event| {
        matches!(&event.kind, SandboxEventKind::Failed { failure: recorded } if *recorded == failure)
    });
    assert_eq!(
        (recorded.count(), active_events(&events)),
        (1, 0),
        "{events:?}"
    );
    assert_public_pause_refused(fixture, &failed.id).await;
    constructed(|| assert_identical_replay(fixture, create, committed, cause)).await;
}

fn active_events(events: &[SandboxEvent]) -> usize {
    let active = |event: &&SandboxEvent| {
        matches!(
            event.kind,
            SandboxEventKind::StatusChanged {
                to: SandboxStatus::Active,
                ..
            }
        )
    };
    events.iter().filter(active).count()
}

fn assert_same_operation(lease: &ActiveOpLease, original: &ActiveOpLease) {
    assert_eq!(lease.op_id, original.op_id, "{lease:?}");
    assert_eq!(lease.op_kind, original.op_kind, "{lease:?}");
    assert_eq!(lease.originating_fence(), original.originating_fence());
    assert_eq!(lease.deadline_at_ms, original.deadline_at_ms, "{lease:?}");
}

async fn parent_row(fixture: &FencedNativeFixture, create: &PinnedCreate) -> Document {
    let rows = fixture.database().collection::<Document>("sandboxes");
    let row = rows.find_one(doc! {"_id": create.sandbox.id.as_str()});
    row.read_concern(ReadConcern::majority())
        .await
        .unwrap()
        .unwrap()
}

/// Wait on the Mongo clock for the original Create deadline without running
/// the worker, then drive the production worker until its claim fences the
/// rollback. Receiver custody has its own confirmation budgets
/// (`agent_manager/takeover.rs`), so its timeout is a retryable outcome; any
/// other error, including a post-deadline roster refusal, fails the test.
pub(in super::super) async fn run_until_rollback_fenced(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    worker: &SandboxWorker,
    bound: Duration,
) {
    let phases = fixture.store.sandbox_phases("provisioning");
    let deadline = create.operation.deadline_at_ms;
    let mut results = Vec::new();
    let mut first_run = None;
    let polled = tokio::time::timeout(bound, async {
        loop {
            let current = observe_withheld(fixture, create).await;
            assert_eq!(current.status, SandboxStatus::Provisioning, "{current:?}");
            let lease = current.in_flight_operation().unwrap();
            assert_same_operation(lease, &create.operation);
            let server = phases.server_time_ms().await.unwrap();
            if server < deadline {
                assert_eq!(lease.phase, OpExecPhase::Executing, "{lease:?}");
            } else if lease.phase == OpExecPhase::FencingRollback {
                return;
            } else {
                first_run.get_or_insert(server);
                let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
                assert!(custody_timeout(&result) || result.is_ok(), "{result:?}");
                results.push(format!("{server}:{result:?}"));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await;
    assert!(polled.is_ok(), "never fenced: {results:?}");
    let first_run = first_run.expect("a worker call fenced the rollback");
    eprintln!("first rollback call at server {first_run} (deadline {deadline}): {results:?}");
    assert!(first_run >= deadline);
    assert!(phases.server_time_ms().await.unwrap() >= deadline);
    let row = parent_row(fixture, create).await;
    let cause = mongodb::bson::serialize_to_bson(&RollbackCause::Deadline).unwrap();
    assert_eq!(row.get("op_rollback_cause"), Some(&cause), "{row:?}");
}

/// The original Create crossed its deadline and its rollback is fenced with
/// the Deadline cause under the same operation. Further worker runs keep it
/// fenced, Provisioning and unpublished: the deterministic native provider
/// never proves Create allocation finality, so the rollback cannot settle.
pub(in super::super) async fn assert_rollback_fenced(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    worker: &SandboxWorker,
) {
    let phases = fixture.store.sandbox_phases("provisioning");
    let server = phases.server_time_ms().await.unwrap();
    assert!(server >= create.operation.deadline_at_ms);
    for _ in 0..5 {
        let current = observe_withheld(fixture, create).await;
        assert_eq!(current.status, SandboxStatus::Provisioning, "{current:?}");
        assert!(current.failure.is_none(), "{current:?}");
        let lease = current.in_flight_operation().unwrap();
        assert_eq!(lease.phase, OpExecPhase::FencingRollback, "{lease:?}");
        assert_same_operation(lease, &create.operation);
        let row = parent_row(fixture, create).await;
        let cause = mongodb::bson::serialize_to_bson(&RollbackCause::Deadline).unwrap();
        assert_eq!(row.get("op_rollback_cause"), Some(&cause), "{row:?}");
        let events = fixture
            .store
            .sandbox_events(&current.id, 0, 200)
            .await
            .unwrap();
        let failed = events
            .iter()
            .filter(|event| matches!(event.kind, SandboxEventKind::Failed { .. }));
        assert_eq!(
            (failed.count(), active_events(&events)),
            (0, 0),
            "{events:?}"
        );
        assert_public_pause_refused(fixture, &current.id).await;
        let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
        eprintln!("fenced rollback run at {}: {result:?}", now_ms());
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The fixture provider now reports finality for the original allocation,
/// which it dispatched through the journaled path. The production worker
/// reaches that finality, captures the rollback and commits the Phase R
/// terminal itself. Logs each worker result observed.
pub(in super::super) async fn drive_rollback_commit(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    worker: &SandboxWorker,
) -> CommittedRollback {
    let backend = fixture.backend();
    assert!(backend.journaled_create.load(Ordering::SeqCst));
    backend.create_finality.store(true, Ordering::SeqCst);
    let bound = SystemTime::now() + Duration::from_secs(60);
    let mut results = Vec::new();
    loop {
        let current = fixture.stored(&create.sandbox.id).await;
        if current.status == SandboxStatus::Failed {
            eprintln!("rollback commit runs: {results:?}");
            return applied_commit(create);
        }
        assert_eq!(current.status, SandboxStatus::Provisioning, "{current:?}");
        assert!(
            SystemTime::now() < bound,
            "no Phase R: {current:?} {results:?}"
        );
        let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
        assert!(custody_timeout(&result) || result.is_ok(), "{result:?}");
        results.push(format!("{}:{result:?}", now_ms()));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// The exact inputs of the production worker's applied Phase R commit,
/// recorded by the Create rollback entry point.
pub(in super::super) type CommittedRollback = CommittedCreateRollback;

/// The one applied Create rollback commit for this Sandbox.
pub(in super::super) fn applied_commit(create: &PinnedCreate) -> CommittedRollback {
    let mut applied = CommittedCreateRollback::take(&create.sandbox.id);
    assert_eq!(applied.len(), 1, "one applied Create rollback commit");
    applied.pop().unwrap()
}

/// Replaying the identical committed inputs through a fresh store confirms
/// the stored terminal and changes no parent, event, child or debt row.
async fn assert_identical_replay(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    committed: CommittedRollback,
    cause: RollbackCause,
) {
    let row = parent_row(fixture, create).await;
    let lease = row.get_document("op_lease").unwrap().clone();
    let lease: ActiveOpLease = mongodb::bson::deserialize_from_document(lease).unwrap();
    assert_eq!(lease, committed.ctx.lease, "{row:?}");
    assert_eq!(lease.phase, OpExecPhase::FencingRollback, "{lease:?}");
    assert_same_operation(&lease, &create.operation);
    assert_eq!(committed.cause, cause);
    let proof = mongodb::bson::serialize_to_bson(committed.proof.observation()).unwrap();
    assert_eq!(row.get("op_rollback_proof"), Some(&proof), "{row:?}");
    let terminal = row.get_document("op_terminal_result").unwrap().clone();
    let before = durable_rows(fixture).await;
    let database = fixture.database();
    let fresh = crate::store::MongoSandboxStore::open(database.client(), database.name());
    let fresh = fresh.await.unwrap();
    let CommittedCreateRollback {
        ctx,
        proof,
        cause,
        receipt,
        at,
    } = committed;
    let replay = constructed(|| {
        fresh.commit_create_rollback(&ctx, proof.clone(), cause, receipt.clone(), &at)
    });
    let replay = replay.await;
    eprintln!(
        "replay {cause:?} op {} fence {} originating {} terminal {terminal:?}: {replay:?}",
        ctx.lease.op_id,
        ctx.lease.op_fence,
        ctx.lease.originating_fence()
    );
    assert!(matches!(replay, Ok(Confirmed::Replayed(()))), "{replay:?}");
    assert_eq!(durable_rows(fixture).await, before);
    assert!(CommittedCreateRollback::take(&create.sandbox.id).is_empty());
    let committed = CommittedCreateRollback {
        ctx,
        proof,
        cause,
        receipt,
        at,
    };
    constructed(|| assert_set_only_receipt_replay(fixture, create, &fresh, committed, terminal))
        .await;
}

/// A terminal settled before retry cleanup kept its retry schedule, and its
/// receipt digest covered the same set-only publication. The store's own
/// replay predicate confirms that digest for the identical inputs, and they
/// replay against the rebuilt earlier row without changing any durable row.
async fn assert_set_only_receipt_replay(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    store: &crate::store::MongoSandboxStore,
    committed: CommittedRollback,
    terminal: Document,
) {
    let id = &create.sandbox.id;
    let mut staged = SettledCreateRollbackDigest::take(id);
    let settled = staged
        .pop()
        .expect("the applied terminal recorded its digest");
    let CommittedCreateRollback {
        ctx,
        proof,
        cause,
        receipt,
        at,
    } = committed;
    // The digest covered exactly the set-only publication: no retry cleanup
    // and no retry field. A cold Create stages no companion result.
    let operators: Vec<_> = settled.mutation.keys().map(String::as_str).collect();
    assert_eq!(operators, ["$set"], "{:?}", settled.mutation);
    let set = settled.mutation.get_document("$set").unwrap();
    for transient in ["op_retry_at_ms", "op_attempt"] {
        assert!(!set.contains_key(transient), "{transient}: {set:?}");
    }
    assert!(settled.companions.is_empty(), "{:?}", settled.companions);
    let before = durable_rows(fixture).await;
    // The replay predicate accepts the stored receipt for the set-only
    // encoding and refuses it once retry cleanup joins the digest.
    let phases = store.sandbox_phases("provisioning");
    let set_only = constructed(|| {
        phases.commit_rollback_phase(&ctx, proof.clone(), cause, settled.mutation.clone())
    })
    .await;
    assert!(
        matches!(set_only, Ok(Confirmed::Replayed(()))),
        "{set_only:?}"
    );
    let mut hashed_cleanup = settled.mutation.clone();
    hashed_cleanup.insert("$unset", doc! {"op_retry_at_ms": "", "op_attempt": ""});
    let unset =
        constructed(|| phases.commit_rollback_phase(&ctx, proof.clone(), cause, hashed_cleanup))
            .await;
    assert!(matches!(unset, Ok(Confirmed::Superseded)), "{unset:?}");
    assert_eq!(durable_rows(fixture).await, before);
    // Rebuild the earlier row: the same receipt with the retry schedule the
    // parent carried before its terminal.
    let rows = fixture.database().collection::<Document>("sandboxes");
    let majority = mongodb::options::WriteConcern::majority();
    let filter = doc! {"_id": id.as_str()};
    if !settled.retry_schedule.is_empty() {
        let restore = doc! {"$set": settled.retry_schedule.clone()};
        let restore = rows.update_one(filter.clone(), restore);
        restore.write_concern(majority.clone()).await.unwrap();
    }
    let earlier = parent_row(fixture, create).await;
    let receipt_field = earlier.get_document("op_terminal_result").ok();
    assert_eq!(receipt_field, Some(&terminal), "{earlier:?}");
    for (field, value) in &settled.retry_schedule {
        assert_eq!(earlier.get(field), Some(value), "{earlier:?}");
    }
    let rebuilt = durable_rows(fixture).await;
    let replay = constructed(|| store.commit_create_rollback(&ctx, proof, cause, receipt, &at));
    let replay = replay.await;
    eprintln!(
        "set-only receipt {cause:?} retry {:?}: set-only {set_only:?} with cleanup {unset:?} \
         earlier-row replay {replay:?}",
        settled.retry_schedule
    );
    assert!(matches!(replay, Ok(Confirmed::Replayed(()))), "{replay:?}");
    assert_eq!(durable_rows(fixture).await, rebuilt);
    assert!(CommittedCreateRollback::take(id).is_empty());
    assert!(SettledCreateRollbackDigest::take(id).is_empty());
    // Return the row to its settled form for the rest of the scenario.
    if !settled.retry_schedule.is_empty() {
        let clear: Document = settled
            .retry_schedule
            .keys()
            .map(|field| (field.clone(), mongodb::bson::Bson::from("")))
            .collect();
        let clear = rows.update_one(filter, doc! {"$unset": clear});
        clear.write_concern(majority).await.unwrap();
    }
    assert_eq!(durable_rows(fixture).await, before);
}

/// Every parent, event, child, binding, admission and debt row, by majority.
async fn durable_rows(fixture: &FencedNativeFixture) -> Vec<(&'static str, Vec<Document>)> {
    let mut rows = Vec::new();
    for name in [
        "sandboxes",
        "sandbox_events",
        "workspaces",
        "worktrees",
        "agents",
        "agent_reuse_bindings",
        "agent_log",
        "sandbox_admissions",
        "outbox_debts",
    ] {
        let collection = fixture.database().collection::<Document>(name);
        let find = collection.find(doc! {}).sort(doc! {"_id": 1});
        let cursor = find.read_concern(ReadConcern::majority()).await.unwrap();
        rows.push((name, cursor.try_collect().await.unwrap()));
    }
    rows
}

fn custody_timeout<T>(result: &Result<T, SandboxStoreError>) -> bool {
    matches!(result, Err(SandboxStoreError::Unavailable(message))
        if message == "Sandbox receiver custody deadline passed")
}

/// Select the journaled allocation path for the Create this fixture is about
/// to dispatch, so its provider can later prove that allocation's finality.
pub(in super::super) fn journal_original_allocation(fixture: &FencedNativeFixture, on: bool) {
    fixture
        .backend()
        .journaled_create
        .store(on, Ordering::SeqCst);
}
