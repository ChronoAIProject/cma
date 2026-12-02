use super::super::atomic_retire::guard_error;
use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::store::transaction_terminal::GuardedTerminal;
use crate::store::work_schema::sandbox_phase_filter;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
};
use futures_util::future::BoxFuture;
use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use layer2_core::sandbox::Sandbox;
use mongodb::bson::{self, Document};
use mongodb::{ClientSession, Collection};

pub(in crate::store::sandbox_transactions) const CAUSE: &str = "op_rollback_cause";
const RETRY_AT: &str = "op_retry_at_ms";

pub(crate) struct MongoSandboxPhases<'a> {
    pub(in crate::store::sandbox_transactions) store: &'a MongoSandboxStore,
    pub(in crate::store::sandbox_transactions) status: &'static str,
}

enum PhaseWrite<T> {
    Known(Confirmed<T>),
    Unknown {
        session: Box<ClientSession>,
        error: mongodb::error::Error,
        applied: T,
    },
}

struct RollbackMarker {
    cause: RollbackCause,
    failure: Option<bson::Bson>,
}

impl RollbackMarker {
    fn qualify(self, phase: Document) -> Result<Document, SandboxStoreError> {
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

    async fn write_rollback_marker(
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

    pub(in crate::store::sandbox_transactions) async fn write_phase_where(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        predicate: Document,
        mutation: Document,
    ) -> Result<Confirmed<()>, SandboxStoreError> {
        self.write_phase_where_in_session(ctx, session, predicate, mutation)
            .await
            .map_err(domain_error)
    }

    async fn write_phase_where_in_session(
        &self,
        ctx: &OperationContext,
        session: &mut ClientSession,
        predicate: Document,
        mutation: Document,
    ) -> Result<Confirmed<()>, ApplyError> {
        transition_with_fence_where(
            &self.store.sandboxes,
            session,
            ctx.resource_id(),
            ctx.lease.op_fence,
            self.status,
            predicate,
            mutation,
        )
        .await
        .map(Into::into)
        .map_err(guard_error)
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

    async fn run_phase_write<T: Send>(
        &self,
        ctx: &OperationContext,
        write: impl for<'tx> Fn(
                &'tx Self,
                &'tx OperationContext,
                &'tx mut ClientSession,
            ) -> BoxFuture<'tx, Result<Confirmed<T>, ApplyError>>
            + Send,
    ) -> Result<PhaseWrite<T>, SandboxStoreError> {
        let mut last_error = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            crate::store::contention::backoff(attempt).await;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            match start_transaction(&mut session).await {
                Ok(()) => {}
                Err(error) if is_transient(&error) => {
                    last_error = Some(error);
                    continue;
                }
                Err(error) => return Err(unavailable(error)),
            }
            let applied = match write(self, ctx, &mut session).await {
                Ok(Confirmed::Applied(applied)) => applied,
                Ok(refusal) => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return Ok(PhaseWrite::Known(refusal));
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_error = Some(error);
                    continue;
                }
                Err(error) => {
                    let _ = session.abort_guarded().await;
                    return Err(domain_error(error));
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => {
                    return Ok(PhaseWrite::Known(Confirmed::Applied(applied)))
                }
                CommitOutcome::Unknown(error) => {
                    return Ok(PhaseWrite::Unknown {
                        session: Box::new(session),
                        error,
                        applied,
                    });
                }
                CommitOutcome::Retry(error) => last_error = Some(error),
                CommitOutcome::Failed(error) => return Err(unavailable(error)),
            }
        }
        Err(unavailable(
            last_error.expect("each phase retry records its error"),
        ))
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for MongoSandboxPhases<'_> {
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        match self
            .run_phase_write(ctx, |phases, ctx, session| {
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
            } => {
                let predicate =
                    applied.qualify(self.filters(ctx, OpExecPhase::FencingRollback, true)?)?;
                let row = self
                    .store
                    .read_sandbox_operation_commit(&session, predicate, error)
                    .await?;
                Ok(Confirmed::Replayed(Self::cause(&row)?))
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
            .run_phase_write(ctx, |phases, ctx, session| {
                Box::pin(phases.apply_retry(ctx, session, ready_at_ms, next_attempt))
            })
            .await?
        {
            PhaseWrite::Known(result) => Ok(result),
            PhaseWrite::Unknown { session, error, .. } => {
                let mut predicate = self.filters(&next, OpExecPhase::Executing, true)?;
                predicate.insert(RETRY_AT, ready_at_ms);
                self.store
                    .read_sandbox_operation_commit(&session, predicate, error)
                    .await?;
                Ok(Confirmed::Replayed(()))
            }
        }
    }
}
