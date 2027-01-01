use super::phase_write::Measured;
use super::retained_decisions::sandbox;
use super::retained_revive_readback::{revive, unreachable_session, unreachable_store};
use cma_core_store::guarded::{FenceCheck, GuardedWriteError, TransitionOutcome};
use cma_core_store::sandbox_storage::operation_readback::OperationCommitReadback;
use cma_core_store::sandbox_transactions::operation_phase::{
    marker_readback, recorded_cause, MeasuredPhase, RollbackMarker, SandboxPhaseStore,
    SandboxPhases, CAUSE,
};
use cma_core_store::sandbox_transactions::operation_phase_rules::{
    confirmed_transition, fence_refusal, marker_admission, marker_awaits_deadline, marker_cause,
    marker_parks_update, marker_receipt, marker_saves_usage, marker_write, missing_claim,
    parked_failure, parked_predecessor, parking_row, retry_admission, update_parking,
    FirstRevision, MarkerAdmission, MarkerPlan, MarkerWrite, Parking, ParkingRow, RetryAdmission,
    UpdateParking,
};
use cma_core_store::sandbox_transactions::phase_write_rules::MeasuredOutcome;
use cma_core_store::sandbox_transactions::ApplyError;
use cma_core_store::CoreStore;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use cma_sandbox_domain::OpExecPhase;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::MajorOpKind;
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{doc, Bson, Document};
use mongodb::error::Error;
use mongodb::ClientSession;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// A store whose database never answers. No row is read, so none is decoded.
pub(super) struct Unanswered {
    pub(super) core: CoreStore,
    /// The only kind of operation that this store may measure.
    pub(super) kind: MajorOpKind,
    measured: Measured,
    custody: Option<OperationContext>,
    transitions: AtomicUsize,
    receipts: Option<Mutex<Vec<Document>>>,
    /// The usage is saved without a database.
    saves: bool,
}

impl Unanswered {
    pub(super) async fn new(custody: Option<OperationContext>) -> Self {
        Self {
            core: unreachable_store().await,
            kind: MajorOpKind::ReviveSandbox,
            measured: Measured::default(),
            custody,
            transitions: AtomicUsize::new(0),
            receipts: None,
            saves: false,
        }
    }

    /// Save the usage of every revision. The driver is not reached.
    pub(super) async fn saving() -> Self {
        Self {
            saves: true,
            ..Self::new(None).await
        }
    }

    /// Keep the predicate of each unknown commit. None of them is read.
    pub(super) async fn with_receipts() -> Self {
        Self {
            receipts: Some(Mutex::default()),
            ..Self::new(None).await
        }
    }

    pub(super) fn receipts(&self) -> Vec<Document> {
        self.receipts.as_ref().unwrap().lock().unwrap().clone()
    }

    pub(super) fn transitions(&self) -> usize {
        self.transitions.load(Ordering::Relaxed)
    }

    pub(super) fn measured(&self) -> Vec<MeasuredOutcome> {
        self.measured.outcomes()
    }

    pub(super) fn phases(&self) -> SandboxPhases<'_, Self> {
        SandboxPhases {
            store: self,
            status: "reviving",
        }
    }
}

impl OperationCommitReadback for Unanswered {
    fn read_operation_commit<'a>(
        &'a self,
        _session: &'a ClientSession,
        predicate: Document,
        _error: Error,
    ) -> BoxFuture<'a, Result<Document, SandboxStoreError>> {
        let receipts = self.receipts.as_ref().expect("no commit was sent");
        receipts.lock().unwrap().push(predicate);
        Box::pin(async { Err(SandboxStoreError::Unavailable("unread receipt".into())) })
    }
}

impl SandboxPhaseStore for Unanswered {
    type Measurement = Measured;

    fn core(&self) -> &CoreStore {
        &self.core
    }

    fn measure(&self, kind: MajorOpKind, _phase: MeasuredPhase) -> Measured {
        assert_eq!(kind, self.kind);
        self.measured.clone()
    }

    fn record_transition(&self, outcome: &Result<TransitionOutcome, GuardedWriteError>) {
        assert!(outcome.is_err());
        self.transitions.fetch_add(1, Ordering::Relaxed);
    }

    fn prepare_rollback_marker(
        &self,
        _row: &Document,
        _ctx: &OperationContext,
        _cause: RollbackCause,
    ) -> Result<Option<Sandbox>, ApplyError> {
        panic!("no Sandbox row was read")
    }

    fn replacement_fields(&self, sandbox: &Sandbox) -> Result<Document, SandboxStoreError> {
        Ok(doc! { "status": sandbox.status.name(), "revision": sandbox.revision as i64 })
    }

    fn record_saved<'a>(
        &'a self,
        _session: &'a mut ClientSession,
        _sandbox: &'a Sandbox,
        _expected_revision: u64,
    ) -> BoxFuture<'a, Result<(), ApplyError>> {
        assert!(self.saves, "no marker was applied");
        Box::pin(async { Ok(()) })
    }

    fn refresh_custody<'a>(
        &'a self,
        _ctx: &'a OperationContext,
    ) -> BoxFuture<'a, Result<Option<OperationContext>, SandboxStoreError>> {
        let custody = self.custody.clone();
        Box::pin(async move { Ok(custody) })
    }

    fn schedule_retry_wake(&self, _wake_at: tokio::time::Instant, _ready_at_ms: i64) {}
}

#[tokio::test]
async fn an_unread_row_confirms_no_claim() {
    let store = Unanswered::new(None).await;
    assert!(matches!(
        store.phases().confirm_claim(&revive()).await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(store.measured.outcomes().is_empty());
}

#[tokio::test]
async fn an_unread_row_takes_no_marker_and_no_retry() {
    let store = Unanswered::new(None).await;
    let ctx = revive();
    assert!(matches!(
        store
            .phases()
            .mark_fencing_rollback(&ctx, Some(RollbackCause::Deadline))
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(matches!(
        store
            .phases()
            .schedule_retry(&ctx, ctx.lease.deadline_at_ms)
            .await,
        Err(SandboxStoreError::Unavailable(_))
    ));
    assert!(store.measured.outcomes().len() >= 2);
    assert_eq!(store.transitions.load(Ordering::Relaxed), 0);
}

#[tokio::test]
async fn an_unwritten_marker_saves_no_usage() {
    let store = Unanswered::new(None).await;
    let (_, _, mut session) = unreachable_session().await;
    let mut parked = sandbox();
    parked.revision = 4;
    assert!(store
        .phases()
        .write_rollback_marker(
            &revive(),
            &mut session,
            doc! {},
            RollbackCause::EffectRefused,
            Some(parked),
        )
        .await
        .is_err());
    assert_eq!(store.transitions.load(Ordering::Relaxed), 1);
}

#[tokio::test]
async fn a_refused_retry_sends_no_command() {
    let store = Unanswered::new(None).await;
    let mut ctx = revive();
    assert!(matches!(
        store
            .phases()
            .schedule_retry(&ctx, ctx.lease.deadline_at_ms + 1)
            .await,
        Err(SandboxStoreError::InvalidTransaction(
            "retry exceeds the hard deadline"
        ))
    ));
    ctx.attempt = u32::MAX;
    assert!(matches!(
        store
            .phases()
            .schedule_retry(&ctx, ctx.lease.deadline_at_ms)
            .await,
        Err(SandboxStoreError::InvalidTransaction(
            "operation retry counter is exhausted"
        ))
    ));
    assert!(store.measured.outcomes().is_empty());
}

#[tokio::test]
async fn refreshed_custody_of_a_successor_is_not_reused() {
    let held = revive();
    let mut reused = held.clone();
    reused.owner_epoch += 1;
    let mut successor = held.clone();
    successor.lease.op_fence += 1;
    for (current, kept) in [
        (Some(reused), true),
        (Some(successor), false),
        (None, false),
    ] {
        let expected = current.clone().filter(|_| kept);
        let store = Unanswered::new(current).await;
        assert_eq!(
            store.phases().refresh_incarnation(&held).await.unwrap(),
            expected
        );
    }
}

#[test]
fn a_lost_fence_keeps_its_reason() {
    for (fence, refusal, claim) in [
        (FenceCheck::Current, None, Confirmed::<()>::Superseded),
        (
            FenceCheck::StaleFence,
            Some(Confirmed::<()>::StaleFence),
            Confirmed::StaleFence,
        ),
        (
            FenceCheck::Superseded,
            Some(Confirmed::Superseded),
            Confirmed::Superseded,
        ),
    ] {
        assert_eq!(fence_refusal(fence), refusal);
        assert_eq!(missing_claim(fence), claim);
    }
    for (outcome, confirmed) in [
        (TransitionOutcome::Applied, Confirmed::Applied(())),
        (TransitionOutcome::StaleFence, Confirmed::StaleFence),
        (TransitionOutcome::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(confirmed_transition(outcome), confirmed);
    }
}

#[test]
fn a_marker_needs_an_applicable_cause() {
    let ctx = revive();
    let applies = |cause: RollbackCause| cause.applies_to(&ctx);
    for (cause, applicable, waits) in [
        (RollbackCause::Deadline, true, true),
        (RollbackCause::EffectRefused, true, false),
        (RollbackCause::CreateCredentialExpiry, false, false),
    ] {
        let admission = |phase, awaits_deadline| {
            if applicable {
                MarkerAdmission::Admitted(MarkerPlan {
                    cause,
                    phase,
                    awaits_deadline,
                })
            } else {
                MarkerAdmission::Conflict
            }
        };
        assert_eq!(
            marker_admission(None, Some(cause), applies),
            admission(OpExecPhase::Executing, waits)
        );
        // The recorded cause wins and waits for no clock.
        for named in [None, Some(RollbackCause::EffectRefused)] {
            assert_eq!(
                marker_admission(Some(cause), named, applies),
                admission(OpExecPhase::FencingRollback, false)
            );
        }
        assert_eq!(marker_awaits_deadline(cause), waits);
    }
    assert_eq!(
        marker_admission(None, None, |_| true),
        MarkerAdmission::Superseded
    );
    for kind in [
        MajorOpKind::ProvisionSandbox,
        MajorOpKind::PauseSandbox,
        MajorOpKind::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage,
        MajorOpKind::RetireSandbox,
    ] {
        assert_eq!(
            marker_parks_update(kind),
            kind == MajorOpKind::UpdateSandboxImage,
            "{kind:?}"
        );
    }
}

#[test]
fn a_recorded_marker_is_written_only_to_park_its_request() {
    let update = MajorOpKind::UpdateSandboxImage;
    assert_eq!(
        parking_row(update, Some("row")),
        ParkingRow::Recorded("row")
    );
    assert_eq!(parking_row(update, None::<&str>), ParkingRow::Ready);
    for recorded in [None, Some("row")] {
        assert_eq!(
            parking_row(MajorOpKind::ReviveSandbox, recorded),
            ParkingRow::Unneeded
        );
    }
    for (recorded, parking, write) in [
        (true, Parking::Unneeded, MarkerWrite::Replay),
        (true, Parking::Read(None), MarkerWrite::Replay),
        (
            true,
            Parking::Read(Some("parked")),
            MarkerWrite::Write(Some("parked")),
        ),
        (false, Parking::Unneeded, MarkerWrite::Write(None)),
        (false, Parking::Read(None), MarkerWrite::Write(None)),
        (
            false,
            Parking::Read(Some("parked")),
            MarkerWrite::Write(Some("parked")),
        ),
        (false, Parking::Missing, MarkerWrite::Superseded),
    ] {
        assert_eq!(marker_write(recorded, parking), write, "{recorded}");
    }
}

#[test]
fn an_update_parks_its_own_target_once() {
    let park = |admitted, retained: Result<&'static str, &'static str>, phase, failure| {
        update_parking(admitted, || retained, |l, r| l == r, phase, failure)
    };
    let own = |phase, failure| park(Some("v2"), Ok("v2"), phase, failure);
    let (executing, rollback) = (
        Some(OpExecPhase::Executing),
        Some(OpExecPhase::FencingRollback),
    );
    assert_eq!(own(executing, Some(None)), Ok(UpdateParking::Park(None)));
    assert_eq!(
        own(executing, Some(Some("prior"))),
        Ok(UpdateParking::Park(Some("prior")))
    );
    assert_eq!(own(rollback, Some(None)), Ok(UpdateParking::Park(None)));
    assert_eq!(
        own(rollback, Some(Some("prior"))),
        Ok(UpdateParking::AlreadyParked)
    );
    assert_eq!(own(None, Some(None)), Ok(UpdateParking::Conflict));
    assert_eq!(own(executing, None), Ok(UpdateParking::Conflict));
    // The target is judged before the operation, and nothing is read without one.
    assert_eq!(
        park(Some("v2"), Ok("v1"), None, None),
        Ok(UpdateParking::Disagrees)
    );
    assert_eq!(park(Some("v2"), Err("corrupt"), None, None), Err("corrupt"));
    assert_eq!(
        park(None, Err("corrupt"), executing, Some(None)),
        Ok(UpdateParking::NotAdmitted)
    );
}

#[test]
fn a_parked_sandbox_names_its_predecessor_and_failure() {
    assert_eq!(
        parked_predecessor(Some(("parked", 8))),
        Ok(Some(("parked", 7)))
    );
    assert_eq!(parked_predecessor(Some(("parked", 0))), Err(FirstRevision));
    assert_eq!(parked_predecessor(None::<(&str, u64)>), Ok(None));
    assert_eq!(parked_failure(Some(Some("failure"))), Some("failure"));
    assert_eq!(parked_failure(Some(None::<&str>)), None);
    assert_eq!(parked_failure(None::<Option<&str>>), None);
}

#[test]
fn a_written_marker_returns_its_receipt() {
    let marker = RollbackMarker {
        cause: RollbackCause::EffectRefused,
        failure: Some(Bson::from("failure")),
    };
    for (written, cause) in [
        (
            Confirmed::Applied(()),
            Confirmed::Applied(RollbackCause::EffectRefused),
        ),
        (
            Confirmed::Replayed(()),
            Confirmed::Replayed(RollbackCause::EffectRefused),
        ),
        (Confirmed::StaleFence, Confirmed::StaleFence),
        (Confirmed::Superseded, Confirmed::Superseded),
    ] {
        assert_eq!(
            marker_saves_usage(&written, true),
            written == Confirmed::Applied(())
        );
        assert!(!marker_saves_usage(&written, false));
        assert_eq!(marker_cause(marker_receipt(written, marker.clone())), cause);
    }
    let phase = doc! { "_id": "sandbox" };
    assert_eq!(
        marker_readback(marker.clone(), phase.clone()).unwrap(),
        doc! {"$and": [phase.clone(), {"$expr": {"$and": [
            {"$eq": ["$op_rollback_cause", {"$literal": "effect_refused"}]},
            {"$eq": ["$record.lifecycle.runtime_update.request.failure", {"$literal": "failure"}]},
        ]}}]}
    );
    let unparked = RollbackMarker {
        failure: None,
        ..marker
    };
    assert_eq!(marker_readback(unparked, phase.clone()).unwrap(), phase);
}

#[test]
fn a_recorded_cause_is_decoded_or_corrupt() {
    assert_eq!(
        recorded_cause(&doc! { CAUSE: "deadline" }).unwrap(),
        RollbackCause::Deadline
    );
    for row in [doc! {}, doc! { CAUSE: "unknown" }] {
        assert!(matches!(
            recorded_cause(&row),
            Err(SandboxStoreError::Corrupt(_))
        ));
    }
}

#[test]
fn a_retry_ends_at_the_deadline() {
    for (ready, deadline, attempt, admission) in [
        (9, 10, 0, RetryAdmission::Attempt(1)),
        (10, 10, 4, RetryAdmission::Attempt(5)),
        (11, 10, 4, RetryAdmission::PastDeadline),
        (11, 10, u32::MAX, RetryAdmission::PastDeadline),
        (10, 10, u32::MAX, RetryAdmission::Exhausted),
    ] {
        assert_eq!(retry_admission(ready, deadline, attempt), admission);
    }
}

#[test]
fn the_deadline_is_judged_by_the_database_clock() {
    use cma_core_store::retained_provider_readback::revive_readback::executing_before_deadline;
    use cma_core_store::sandbox_transactions::operation_phase::deadline_guard;

    let compared = |operator: &str| doc! {"$expr": {operator: [{"$toLong": "$$NOW"}, "$op_lease.deadline_at_ms"]}};
    assert_eq!(deadline_guard("$lt"), [compared("$lt")]);
    assert_eq!(deadline_guard("$gte"), [compared("$gte")]);
    assert_eq!(executing_before_deadline(), compared("$lt"));
}
