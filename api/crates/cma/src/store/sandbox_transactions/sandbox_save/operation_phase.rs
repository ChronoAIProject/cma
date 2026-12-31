use super::super::atomic_retire::guard_error;
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    confirmed_transition, Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::store::work_schema::sandbox_phase_filter;
use crate::telemetry::work::lifecycle::{guarded_cas_outcome, record_cas, CasWorker, TransactionPhase};
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
};
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, Document};
use mongodb::{ClientSession, Collection};

#[path = "operation_phase/phase_write.rs"]
mod phase_write;
pub(in crate::store) use phase_write::abort_attempt;
pub(in crate::store::sandbox_transactions) use phase_write::{finish_readback, PhaseWrite};

pub(in crate::store::sandbox_transactions) const CAUSE: &str = "op_rollback_cause";
const RETRY_AT: &str = "op_retry_at_ms";

pub(crate) struct MongoSandboxPhases<'a> {
    pub(in crate::store::sandbox_transactions) store: &'a MongoSandboxStore,
    pub(in crate::store::sandbox_transactions) status: &'static str,
}

pub(in crate::store::sandbox_transactions) struct RollbackMarker {
    pub(in crate::store::sandbox_transactions) cause: RollbackCause,
    failure: Option<bson::Bson>,
}

impl RollbackMarker {
    pub(in crate::store::sandbox_transactions) fn qualify(
        self,
        phase: Document,
    ) -> Result<Document, SandboxStoreError> {
        let Some(failure) = self.failure else {
            return Ok(phase);
        };
        Ok(doc! {"$and": [phase, {"$expr": {"$and": [
            {"$eq": ["$op_rollback_cause", {"$literal": value(&self.cause)?}]},
            {"$eq": ["$record.lifecycle.runtime_update.request.failure", {"$literal": failure}]},
        ]}}]})
    }
}

fn domain_error(error: ApplyError) -> SandboxStoreError {
    match error {
        ApplyError::Domain(error) => error,
        ApplyError::Driver(error) => unavailable(error),
    }
}

impl MongoSandboxStore {
    pub(crate) fn sandbox_phases(&self, status: &'static str) -> MongoSandboxPhases<'_> {
        MongoSandboxPhases {
            store: self,
            status,
        }
    }
}

pub(in crate::store::sandbox_transactions) fn unavailable(
    error: impl std::fmt::Display,
) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

pub(in crate::store::sandbox_transactions) fn guarded_error(
    error: GuardedWriteError,
) -> SandboxStoreError {
    match error {
        GuardedWriteError::Mongo(error) => unavailable(error),
        GuardedWriteError::Invalid(message) => SandboxStoreError::Corrupt(message),
    }
}

pub(in crate::store::sandbox_transactions) fn value<T: serde::Serialize>(
    item: &T,
) -> Result<mongodb::bson::Bson, SandboxStoreError> {
    bson::serialize_to_bson(item).map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
}

impl MongoSandboxPhases<'_> {
    pub(crate) async fn confirm_claim(
        &self,
        ctx: &OperationContext,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if self.read_phase(ctx, ctx.lease.phase).await?.is_some() {
            return Ok(Confirmed::Applied(()));
        }
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        let fence = check_fence(
            &self.store.sandboxes,
            &mut session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guarded_error)?;
        Ok(match fence {
            FenceCheck::StaleFence => Confirmed::StaleFence,
            FenceCheck::Current | FenceCheck::Superseded => Confirmed::Superseded,
        })
    }

    pub(in crate::store::sandbox_transactions) fn filters(
        &self,
        ctx: &OperationContext,
        phase: OpExecPhase,
        require_lease: bool,
    ) -> Result<Document, SandboxStoreError> {
        sandbox_phase_filter(self.status, ctx, phase, require_lease)
    }

    async fn read_phase(
        &self,
        ctx: &OperationContext,
        phase: OpExecPhase,
    ) -> Result<Option<Document>, SandboxStoreError> {
        self.store
            .sandboxes
            .find_one(self.filters(ctx, phase, true)?)
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)
    }

    pub(in crate::store::sandbox_transactions) fn cause(
        row: &Document,
    ) -> Result<RollbackCause, SandboxStoreError> {
        row.get(CAUSE)
            .ok_or_else(|| SandboxStoreError::Corrupt("rollback cause is missing".into()))
            .and_then(|cause| {
                bson::deserialize_from_bson(cause.clone())
                    .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
            })
    }

    async fn apply_marker(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let collection: &Collection<Document> = &self.store.sandboxes;
        match check_fence(collection, session, ctx.resource_id(), ctx.lease.op_fence)
            .await
            .map_err(guard_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let rollback = self
            .filters(ctx, OpExecPhase::FencingRollback, true)
            .map_err(ApplyError::Domain)?;
        if let Some(row) = collection
            .find_one(rollback.clone())
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
        {
            let persisted_cause = Self::cause(&row).map_err(ApplyError::Domain)?;
            if !persisted_cause.applies_to(ctx) {
                return Err(ApplyError::Domain(SandboxStoreError::Conflict));
            }
            let next = if ctx.lease.op_kind == MajorOpKind::UpdateSandboxImage {
                super::super::atomic_update::prepare_rollback_marker(&row, ctx, persisted_cause)?
            } else {
                None
            };
            if next.is_some() {
                return self
                    .write_rollback_marker(ctx, session, rollback, persisted_cause, next)
                    .await;
            }
            return Ok(Confirmed::Replayed(RollbackMarker {
                cause: persisted_cause,
                failure: None,
            }));
        }
        let Some(cause) = cause else {
            return Ok(Confirmed::Superseded);
        };
        if !cause.applies_to(ctx) {
            return Err(ApplyError::Domain(SandboxStoreError::Conflict));
        }
        let mut ready = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        if cause == RollbackCause::Deadline {
            ready.insert(
                "$and",
                [doc! { "$expr": {
                    "$gte": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"]
                } }],
            );
        }
        let next = if ctx.lease.op_kind == MajorOpKind::UpdateSandboxImage {
            let Some(row) = collection
                .find_one(ready.clone())
                .session(&mut *session)
                .await
                .map_err(ApplyError::Driver)?
            else {
                return Ok(Confirmed::Superseded);
            };
            super::super::atomic_update::prepare_rollback_marker(&row, ctx, cause)?
        } else {
            None
        };
        self.write_rollback_marker(ctx, session, ready, cause, next)
            .await
    }

    pub(in crate::store::sandbox_transactions) async fn write_rollback_marker(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        mut predicate: Document,
        cause: RollbackCause,
        next: Option<Sandbox>,
    ) -> Result<Confirmed<RollbackMarker>, ApplyError> {
        let mut fields = match &next {
            Some(sandbox) => {
                predicate.insert(
                    "revision",
                    signed(sandbox.revision - 1, "rollback revision")
                        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error)))?,
                );
                sandbox_replacement_fields(sandbox).map_err(ApplyError::Domain)?
            }
            None => Document::new(),
        };
        fields.insert(
            "op_lease.phase",
            value(&OpExecPhase::FencingRollback).map_err(ApplyError::Domain)?,
        );
        fields.insert(CAUSE, value(&cause).map_err(ApplyError::Domain)?);
        let result = self
            .write_phase_where_in_session(ctx, session, predicate, doc! { "$set": fields })
            .await?;
        if let Some(next) = next
            .as_ref()
            .filter(|_| matches!(result, Confirmed::Applied(())))
        {
            crate::store::sandbox_usage::save::record_saved(
                self.store,
                session,
                next,
                next.revision - 1,
            )
            .await?;
        }
        let receipt = RollbackMarker {
            cause,
            failure: next
                .as_ref()
                .and_then(Sandbox::runtime_update_request)
                .and_then(|request| request.failure.as_ref())
                .map(value)
                .transpose()
                .map_err(ApplyError::Domain)?,
        };
        Ok(match result {
            Confirmed::Applied(()) => Confirmed::Applied(receipt),
            Confirmed::Replayed(()) => Confirmed::Replayed(receipt),
            Confirmed::StaleFence => Confirmed::StaleFence,
            Confirmed::Superseded => Confirmed::Superseded,
        })
    }

    pub(in crate::store::sandbox_transactions) async fn write_phase_where_in_session(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        predicate: Document,
        mutation: Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        let outcome = transition_with_fence_where(
            &self.store.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
            self.status,
            predicate,
            mutation,
        )
        .await;
        record_cas(CasWorker::Sandbox, guarded_cas_outcome(&outcome));
        outcome.map(confirmed_transition).map_err(guard_error)
    }

    async fn apply_retry(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        ready_at_ms: i64,
        next_attempt: u32,
    ) -> Result<Confirmed<()>, ApplyError> {
        match check_fence(
            &self.store.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guard_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        let mut predicate = self
            .filters(ctx, OpExecPhase::Executing, true)
            .map_err(ApplyError::Domain)?;
        predicate.insert(
            "$and",
            [doc! {
                "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] },
            }],
        );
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
impl TimeoutPersistence for MongoSandboxPhases<'_> {
    type Error = SandboxStoreError;

    async fn refresh_incarnation(
        &self,
        ctx: &OperationContext,
    ) -> Result<Option<OperationContext>, SandboxStoreError> {
        // A recovering claimant may reuse a receiver, but an old attempt
        // cannot schedule a retry or start rollback under its successor fence.
        Ok(self
            .store
            .refresh_incarnation_context(ctx)
            .await?
            .filter(|current| current.lease.op_fence == ctx.lease.op_fence))
    }

    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        match self
            .run_phase_write(ctx, TransactionPhase::Rollback, |phases, ctx, session| {
                Box::pin(phases.apply_marker(ctx, session, cause))
            })
            .await?
        {
            PhaseWrite::Known(result) => Ok(match result {
                Confirmed::Applied(marker) => Confirmed::Applied(marker.cause),
                Confirmed::Replayed(marker) => Confirmed::Replayed(marker.cause),
                Confirmed::StaleFence => Confirmed::StaleFence,
                Confirmed::Superseded => Confirmed::Superseded,
            }),
            PhaseWrite::Unknown {
                session,
                error,
                applied,
                measurement,
            } => {
                let result = async {
                    let predicate = applied.qualify(self.filters(
                        ctx,
                        OpExecPhase::FencingRollback,
                        true,
                    )?)?;
                    let row = self
                        .store
                        .read_sandbox_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(Self::cause(&row)?))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    async fn schedule_retry(
        &self,
        ctx: &OperationContext,
        ready_at_ms: i64,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        if ready_at_ms > ctx.lease.deadline_at_ms {
            return Err(SandboxStoreError::InvalidTransaction(
                "retry exceeds the hard deadline",
            ));
        }
        let mut next = ctx.clone();
        next.attempt = ctx
            .attempt
            .checked_add(1)
            .ok_or(SandboxStoreError::InvalidTransaction(
                "operation retry counter is exhausted",
            ))?;
        let next_attempt = next.attempt;
        match self
            .run_phase_write(ctx, TransactionPhase::Commit, |phases, ctx, session| {
                Box::pin(phases.apply_retry(ctx, session, ready_at_ms, next_attempt))
            })
            .await?
        {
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
                        .read_sandbox_operation_commit(&session, predicate, error)
                        .await?;
                    Ok(Confirmed::Replayed(()))
                }
                .await;
                finish_readback(measurement, result)
            }
        }
    }

    fn arm_retry_wake(&self, wake_at: tokio::time::Instant, ready_at_ms: i64) {
        self.store
            .sandbox_retry_wake
            .schedule_with_wall_clock(wake_at, ready_at_ms);
    }
}
