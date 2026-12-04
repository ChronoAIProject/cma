//! Terminal and fenced rollback of a refused pinned Create, compared with
//! the original operation.
use super::super::public_pause::assert_public_pause_refused;
use super::{now_ms, observe_withheld, PinnedCreate};
use crate::sandbox::worker::fenced_timeout::RollbackCause;
use crate::sandbox::worker::SandboxWorker;
use crate::sandbox::worker_tests::native_suspension_tests::FencedNativeFixture;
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

/// Run the refused Create past its original deadline until the claim fences
/// its rollback, failing on any worker result other than progress or the
/// roster refusal. Logs each result observed.
pub(in super::super) async fn run_until_rollback_fenced(
    fixture: &FencedNativeFixture,
    create: &PinnedCreate,
    worker: &SandboxWorker,
    bound: Duration,
) {
    let deadline = SystemTime::now() + bound;
    let mut results = Vec::new();
    loop {
        let current = observe_withheld(fixture, create).await;
        assert_eq!(current.status, SandboxStatus::Provisioning, "{current:?}");
        let lease = current.in_flight_operation().unwrap();
        if lease.phase == OpExecPhase::FencingRollback {
            eprintln!("later runs until the rollback fenced: {results:?}");
            return;
        }
        assert!(SystemTime::now() < deadline, "never fenced: {current:?}");
        let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
        // Past the original deadline the receiver custody also expires.
        let expired = now_ms() >= create.operation.deadline_at_ms
            && matches!(&result, Err(SandboxStoreError::Unavailable(message))
                if message == "Sandbox receiver custody deadline passed");
        assert!(
            expired
                || matches!(
                    result,
                    Ok(_) | Err(SandboxStoreError::AgentCreationConflict)
                ),
            "{result:?}"
        );
        results.push(format!("{}:{result:?}", now_ms()));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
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
) {
    let backend = fixture.backend();
    assert!(backend.journaled_create.load(Ordering::SeqCst));
    backend.create_finality.store(true, Ordering::SeqCst);
    let bound = SystemTime::now() + Duration::from_secs(60);
    let mut results = Vec::new();
    loop {
        let current = fixture.stored(&create.sandbox.id).await;
        if current.status == SandboxStatus::Failed {
            eprintln!("rollback commit runs: {results:?}");
            return;
        }
        assert_eq!(current.status, SandboxStatus::Provisioning, "{current:?}");
        assert!(
            SystemTime::now() < bound,
            "no Phase R: {current:?} {results:?}"
        );
        let result = worker.run_one(&create.sandbox.id, SystemTime::now()).await;
        let expired = matches!(&result, Err(SandboxStoreError::Unavailable(message))
            if message == "Sandbox receiver custody deadline passed");
        assert!(expired || result.is_ok(), "{result:?}");
        results.push(format!("{}:{result:?}", now_ms()));
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Select the journaled allocation path for the Create this fixture is about
/// to dispatch, so its provider can later prove that allocation's finality.
pub(in super::super) fn journal_original_allocation(fixture: &FencedNativeFixture, on: bool) {
    fixture
        .backend()
        .journaled_create
        .store(on, Ordering::SeqCst);
}
