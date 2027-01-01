//! Confirm, mark and retry one Sandbox operation under its fence.

use super::operation_phase_rules::{
    self as rules, confirmed_transition, fence_refusal, marker_admission, marker_cause,
    marker_readback_scope, marker_receipt, marker_saves_usage, marker_write, missing_claim,
    parked_failure, parked_predecessor, parking_row, refreshed_fence, retry_admission,
    stored_cause, FirstRevision, MarkerAdmission, MarkerReadback, MarkerWrite, Parking, ParkingRow,
    RetryAdmission,
};
use super::phase_write::{finish_readback, unavailable, PhaseWrite, TransactionMeasurement};
use super::ApplyError;
use crate::guarded::{
    check_fence, transition_with_fence_where, GuardedWriteError, TransitionOutcome,
};
use crate::sandbox_storage::operation_readback::OperationCommitReadback;
use crate::work_schema::numbered_phase::operation_phase_filter;
use crate::CoreStore;
use cma_kit_mongo::signed;
use cma_operation_runner::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::store::SandboxStoreError;
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, doc, Bson, Document};
use mongodb::options::ReadConcern;
use mongodb::ClientSession;

/// The stored field of the first rollback cause.
pub const CAUSE: &str = "op_rollback_cause";
const RETRY_AT: &str = "op_retry_at_ms";

/// The recorded cause and the recorded failure of an image update.
pub type RollbackMarker = rules::RollbackMarker<Bson>;

/// The lifecycle step that a transaction is measured as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeasuredPhase {
    Admission,
    Commit,
    Rollback,
}

/// The caller's records, recorder and wake for one phase store.
pub trait SandboxPhaseStore: OperationCommitReadback {
    type Measurement: TransactionMeasurement;

    fn core(&self) -> &CoreStore;

    fn measure(&self, kind: MajorOpKind, phase: MeasuredPhase) -> Self::Measurement;

    /// Record one conditional write of the Sandbox.
    fn record_transition(&self, outcome: &Result<TransitionOutcome, GuardedWriteError>);

    /// Park the failed request of an image update. A row that already parked it
    /// needs no other write.
    fn prepare_rollback_marker(
        &self,
        row: &Document,
        ctx: &OperationContext,
        cause: RollbackCause,
    ) -> Result<Option<Sandbox>, ApplyError>;

    fn replacement_fields(&self, sandbox: &Sandbox) -> Result<Document, SandboxStoreError>;

    /// Save the usage of the parked Sandbox in the same transaction.
    fn record_saved<'a>(
        &'a self,
        session: &'a mut ClientSession,
        sandbox: &'a Sandbox,
        expected_revision: u64,
    ) -> BoxFuture<'a, Result<(), ApplyError>>;

    fn refresh_custody<'a>(
        &'a self,
        ctx: &'a OperationContext,
    ) -> BoxFuture<'a, Result<Option<OperationContext>, SandboxStoreError>>;

    fn schedule_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64);
}

/// The numbered operation of one Sandbox, in its stored status.
pub struct SandboxPhases<'a, S> {
    pub store: &'a S,
    pub status: &'static str,
}

// formal: core — Bind the recorded cause and its failure into the readback of an image update. | sandbox_transactions::operation_phase_rules::marker_readback_scope
pub fn marker_readback(
    marker: RollbackMarker,
    phase: Document,
) -> Result<Document, SandboxStoreError> {
    match marker_readback_scope(marker) {
        MarkerReadback::Phase => Ok(phase),
        MarkerReadback::Exact { cause, failure } => Ok(doc! {"$and": [phase, {"$expr": {"$and": [
            {"$eq": ["$op_rollback_cause", {"$literal": value(&cause)?}]},
            {"$eq": ["$record.lifecycle.runtime_update.request.failure", {"$literal": failure}]},
        ]}}]}),
    }
}

// formal: core — Refuse a row without a cause, then decode the cause. The decoder refuses an unknown one. | sandbox_transactions::operation_phase_rules::stored_cause
pub fn recorded_cause(row: &Document) -> Result<RollbackCause, SandboxStoreError> {
    let cause = stored_cause(row.get(CAUSE))
        .map_err(|_| SandboxStoreError::Corrupt("rollback cause is missing".into()))?;
    bson::deserialize_from_bson(cause.clone())
        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: no decision — Encode one stored value.
pub fn value<T: serde::Serialize>(item: &T) -> Result<Bson, SandboxStoreError> {
    bson::serialize_to_bson(item).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

// formal: blocked — Keep the text of the driver error and name an invalid guarded write as corrupt. | MongoDB driver error | The driver error has no verified form. Each variant keeps its kind, nothing is chosen. | stored_kinds::every_error_keeps_its_kind_and_text
pub fn guarded_error(error: GuardedWriteError) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => unavailable(error),
        GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
    }
}

// formal: blocked — Compare the clock of the database with the stored deadline, in the direction that the caller names. | BSON | No choice here. The filter holds the comparison. | operation_phase::the_deadline_is_judged_by_the_database_clock
#[doc(hidden)]
pub fn deadline_guard(comparison: &str) -> [Document; 1] {
    [doc! { "$expr": { comparison: [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] } }]
}

impl<S: SandboxPhaseStore> SandboxPhases<'_, S> {
    /// Confirm the exact claim, or name why it no longer holds.
    // formal: blocked — Confirm the exact row, else judge its fence. | MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::missing_claim. | operation_phase::an_unread_row_confirms_no_claim
    pub async fn confirm_claim(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let sandboxes = self.store.core().sandboxes();
        let claimed = sandboxes
            .find_one(self.filters(ctx, ctx.lease.phase, true)?)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        if claimed.is_some() {
            return Ok(Confirmed::Applied(()));
        }
        let mut session = sandboxes
            .client()
            .start_session()
            .await
            .map_err(unavailable)?;
        let fence = check_fence(
            &sandboxes,
            &mut session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guarded_error)?;
        Ok(missing_claim(fence))
    }

    // formal: no decision — Build the exact filter of the numbered phase.
    pub fn filters(
        &self,
        ctx: &OperationContext,
        phase: OpExecPhase,
        require_lease: bool,
    ) -> Result<Document, SandboxStoreError> {
        operation_phase_filter(self.status, ctx, phase, require_lease)
    }

    // formal: blocked — Judge the fence, replay the recorded marker or write the first one. | MongoDB driver, BSON and Sandbox aggregate | Decided by sandbox_transactions::operation_phase_rules::fence_refusal, sandbox_transactions::operation_phase_rules::marker_admission, sandbox_transactions::operation_phase_rules::parking_row and sandbox_transactions::operation_phase_rules::marker_write. | operation_phase::an_unread_row_takes_no_marker_and_no_retry
    async fn apply_marker(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let sandboxes = self.store.core().sandboxes();
        let fence = check_fence(&sandboxes, session, ctx.resource_id(), ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let rollback = self
            .filters(ctx, OpExecPhase::FencingRollback, true)
            .map_err(ApplyError::Domain)?;
        let row = sandboxes
            .find_one(rollback)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
        let recorded = row
            .as_ref()
            .map(recorded_cause)
            .transpose()
            .map_err(ApplyError::Domain)?;
        let plan = match marker_admission(recorded, cause, |cause: RollbackCause| {
            cause.applies_to(ctx)
        }) {
            MarkerAdmission::Admitted(plan) => plan,
            MarkerAdmission::Superseded => return Ok(Confirmed::Superseded),
            MarkerAdmission::Conflict => {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
        };
        let mut predicate = self
            .filters(ctx, plan.phase, true)
            .map_err(ApplyError::Domain)?;
        if plan.awaits_deadline {
            predicate.insert("$and", deadline_guard("$gte"));
        }
        let parked = |row: &Document| self.store.prepare_rollback_marker(row, ctx, plan.cause);
        let parking = match parking_row(ctx.lease.op_kind, row) {
            ParkingRow::Unneeded => Parking::Unneeded,
            ParkingRow::Recorded(row) => Parking::Read(parked(&row)?),
            ParkingRow::Ready => match sandboxes
                .find_one(predicate.clone())
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
            {
                Some(row) => Parking::Read(parked(&row)?),
                None => Parking::Missing,
            },
        };
        match marker_write(recorded.is_some(), parking) {
            MarkerWrite::Superseded => Ok(Confirmed::Superseded),
            MarkerWrite::Replay => Ok(Confirmed::Replayed(RollbackMarker {
                cause: plan.cause,
                failure: None,
            })),
            MarkerWrite::Write(next) => {
                self.write_rollback_marker(ctx, session, predicate, plan.cause, next)
                    .await
            }
        }
    }

    /// Write the rollback phase with its cause, and the parked Sandbox when the
    /// operation is an image update.
    // formal: blocked — Write the marker at the read revision and save usage with an applied change. | MongoDB driver, BSON and async trait | Decided by sandbox_transactions::operation_phase_rules::parked_predecessor, sandbox_transactions::operation_phase_rules::marker_saves_usage, sandbox_transactions::operation_phase_rules::parked_failure and sandbox_transactions::operation_phase_rules::marker_receipt. | operation_phase::an_unwritten_marker_saves_no_usage
    pub async fn write_rollback_marker(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        mut predicate: Document,
        cause: RollbackCause,
        next: Option<Sandbox>,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let parked = parked_predecessor(next.as_ref().map(|sandbox| (sandbox, sandbox.revision)))
            .map_err(|FirstRevision| {
            ApplyError::Domain(SandboxStoreError::Corrupt(
                "parked Sandbox has no predecessor revision".into(),
            ))
        })?;
        let mut fields = match parked {
            Some((sandbox, replaced)) => {
                predicate.insert(
                    "revision",
                    signed(replaced, "rollback revision")
                        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                );
                self.store
                    .replacement_fields(sandbox)
                    .map_err(ApplyError::Domain)?
            }
            None => Document::new(),
        };
        fields.insert(
            "op_lease.phase",
            value(&OpExecPhase::FencingRollback).map_err(ApplyError::Domain)?,
        );
        fields.insert(CAUSE, value(&cause).map_err(ApplyError::Domain)?);
        let written = self
            .write_phase_where_in_session(ctx, session, predicate, doc! { "$set": fields })
            .await?;
        let saves = marker_saves_usage(&written, parked.is_some());
        if let Some((sandbox, replaced)) = parked.filter(|_| saves) {
            self.store.record_saved(session, sandbox, replaced).await?;
        }
        let failure = parked_failure(parked.map(|(sandbox, _)| {
            sandbox
                .runtime_update_request()
                .and_then(|request| request.failure.as_ref())
        }));
        let receipt = RollbackMarker {
            cause,
            failure: failure.map(value).transpose().map_err(ApplyError::Domain)?,
        };
        Ok(marker_receipt(written, receipt))
    }

    /// Change the operation's row under its fence, status and predicate.
    // formal: blocked — Send one guarded write and report its outcome. | MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::confirmed_transition. | operation_phase::an_unwritten_marker_saves_no_usage
    pub async fn write_phase_where_in_session(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        predicate: Document,
        mutation: Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        let outcome = transition_with_fence_where(
            &self.store.core().sandboxes(),
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
            self.status,
            predicate,
            mutation,
        )
        .await;
        self.store.record_transition(&outcome);
        Ok(confirmed_transition(outcome?))
    }

    // formal: blocked — Judge the fence, then record the retry before the stored deadline. | MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::fence_refusal. | operation_phase::an_unread_row_takes_no_marker_and_no_retry
    async fn apply_retry(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        ready_at_ms: i64,
        next_attempt: u32,
    ) -> Result<Confirmed<()>, ApplyError> {
        let sandboxes = self.store.core().sandboxes();
        let fence = check_fence(&sandboxes, session, ctx.resource_id(), ctx.lease.op_fence).await?;
        if let Some(refused) = fence_refusal(fence) {
            return Ok(refused);
        }
        let mut predicate = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        predicate.insert("$and", deadline_guard("$lt"));
        self.write_phase_where_in_session(
            ctx,
            session,
            predicate,
            doc! { "$set": { RETRY_AT: ready_at_ms, "op_attempt": i64::from(next_attempt) } },
        )
        .await
    }
}

#[async_trait::async_trait]
impl<S: SandboxPhaseStore> TimeoutPersistence for SandboxPhases<'_, S> {
    type Error = SandboxStoreError;

    // formal: blocked — A recovering claimant may reuse a receiver. An old attempt cannot schedule a retry or start a rollback under its successor's fence. | async trait and MongoDB driver | Decided by sandbox_transactions::operation_phase_rules::refreshed_fence. | operation_phase::refreshed_custody_of_a_successor_is_not_reused
    async fn refresh_incarnation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        Ok(self
            .store
            .refresh_custody(ctx)
            .await?
            .filter(|current| refreshed_fence(current.lease.op_fence, ctx.lease.op_fence)))
    }

    // formal: blocked — Write the marker and read an unknown commit back with its exact cause. | async trait, MongoDB driver and BSON | Decided by sandbox_transactions::operation_phase_rules::marker_cause, sandbox_transactions::operation_phase_rules::marker_readback_scope and sandbox_transactions::phase_write_rules::readback_outcome. | operation_phase::an_unread_row_takes_no_marker_and_no_retry
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let written = self
            .store
            .core()
            .run_phase_write(
                self,
                ctx,
                || {
                    self.store
                        .measure(ctx.lease.op_kind, MeasuredPhase::Rollback)
                },
                |phases, ctx, session| Box::pin(phases.apply_marker(ctx, session, cause)),
            )
            .await?;
        match written {
            PhaseWrite::Known(marker) => Ok(marker_cause(marker)),
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
                let result = async {
                    let phase = self.filters(ctx, OpExecPhase::FencingRollback, true)?;
                    let predicate = marker_readback(applied, phase)?;
                    let row = self
                        .store
                        .read_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(recorded_cause(&row)?))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    // formal: blocked — Admit the next attempt before the deadline and read an unknown commit back. | async trait, MongoDB driver and BSON | Decided by sandbox_transactions::operation_phase_rules::retry_admission and sandbox_transactions::phase_write_rules::readback_outcome. | operation_phase::a_refused_retry_sends_no_command
    async fn schedule_retry(
        &self,
        ctx: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        let next_attempt = match retry_admission(ready_at_ms, ctx.lease.deadline_at_ms, ctx.attempt)
        {
            RetryAdmission::Attempt(next) => next,
            RetryAdmission::PastDeadline => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "retry exceeds the hard deadline",
                ));
            }
            RetryAdmission::Exhausted => {
                return Err(SandboxStoreError::InvalidTransaction(
                    "operation retry counter is exhausted",
                ));
            }
        };
        let mut next = ctx.clone();
        next.attempt = next_attempt;
        let written = self
            .store
            .core()
            .run_phase_write(
                self,
                ctx,
                || self.store.measure(ctx.lease.op_kind, MeasuredPhase::Commit),
                |phases, ctx, session| {
                    Box::pin(phases.apply_retry(ctx, session, ready_at_ms, next_attempt))
                },
            )
            .await?;
        match written {
            PhaseWrite::Known(result) => Ok(result),
            PhaseWrite::Unknown {
                session,
                error,
                measurement,
                ..
            } => {
                let result = async {
                    let mut predicate = self.filters(&next, OpExecPhase::Executing, true)?;
                    predicate.insert(RETRY_AT, ready_at_ms);
                    self.store
                        .read_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(()))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    // formal: no decision — Pass the wake to the caller's scheduler.
    fn arm_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64) {
        self.store.schedule_retry_wake(wake_at, ready_at_ms);
    }
}
