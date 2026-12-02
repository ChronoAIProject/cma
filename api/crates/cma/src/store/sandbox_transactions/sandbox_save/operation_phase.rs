use super::*;
use crate::sandbox::worker::fenced_timeout::{
    Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
};
use crate::store::transaction_terminal::GuardedTerminal;
use crate::store::work_schema::sandbox_phase_filter;
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, GuardedWriteError,
};
use layer2_core::sandbox::lifecycle::OpExecPhase;
use mongodb::bson::{self, Document};
use mongodb::{ClientSession, Collection};

pub(in crate::store::sandbox_transactions) const CAUSE: &str = "op_rollback_cause";
const RETRY_AT: &str = "op_retry_at_ms";

pub(crate) struct MongoSandboxPhases<'a> {
    pub(in crate::store::sandbox_transactions) store: &'a MongoSandboxStore,
    pub(in crate::store::sandbox_transactions) status: &'static str,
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
        if self.read_phase(ctx, ctx.lease.phase, None).await?.is_some() {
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

    pub(in crate::store::sandbox_transactions) async fn read_phase(
        &self,
        ctx: &OperationContext,
        phase: OpExecPhase,
        session: Option<&mut ClientSession>,
    ) -> Result<Option<Document>, SandboxStoreError> {
        let query = self
            .store
            .sandboxes
            .find_one(self.filters(ctx, phase, true)?);
        match session {
            Some(session) => query.session(session).await,
            None => query.read_concern(ReadConcern::majority()).await,
        }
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
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let collection: &Collection<Document> = &self.store.sandboxes;
        match check_fence(collection, session, ctx.resource_id(), ctx.lease.op_fence)
            .await
            .map_err(guarded_error)?
        {
            FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
            FenceCheck::Superseded => return Ok(Confirmed::Superseded),
            FenceCheck::Current => {}
        }
        if let Some(row) = self
            .read_phase(ctx, OpExecPhase::FencingRollback, Some(session))
            .await?
        {
            return Ok(Confirmed::Replayed(Self::cause(&row)?));
        }
        let Some(cause) = cause else {
            return Ok(Confirmed::Superseded);
        };
        let mut ready = self.filters(ctx, OpExecPhase::Executing, true)?;
        if cause == RollbackCause::Deadline {
            ready.insert(
                "$and",
                [doc! { "$expr": {
                    "$gte": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"]
                } }],
            );
        }
        let result = self
            .write_phase_where(
                ctx,
                session,
                ready,
                doc! { "$set": {
                    "op_lease.phase": value(&OpExecPhase::FencingRollback)?,
                    CAUSE: value(&cause)?,
                } },
            )
            .await?;
        Ok(match result {
            Confirmed::Applied(()) => Confirmed::Applied(cause),
            Confirmed::Replayed(()) => Confirmed::Replayed(cause),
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
        .map_err(guarded_error)
    }
}

#[async_trait::async_trait]
impl TimeoutPersistence for MongoSandboxPhases<'_> {
    async fn mark_fencing_rollback(
        &self,
        ctx: &OperationContext,
        cause: Option<RollbackCause>,
    ) -> Result<Confirmed<RollbackCause>, SandboxStoreError> {
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let applied = match self.apply_marker(ctx, &mut session, cause).await {
            Ok(applied @ Confirmed::Applied(_)) => applied,
            result => {
                session.abort_guarded().await.map_err(unavailable)?;
                return result;
            }
        };
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(applied),
            CommitOutcome::Unknown(error) => {
                let row = self
                    .store
                    .read_sandbox_operation_commit(
                        &session,
                        self.filters(ctx, OpExecPhase::FencingRollback, true)?,
                        error,
                    )
                    .await?;
                Ok(Confirmed::Replayed(Self::cause(&row)?))
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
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
        let mut session = self
            .store
            .client
            .start_session()
            .await
            .map_err(unavailable)?;
        start_transaction(&mut session).await.map_err(unavailable)?;
        let collection = &self.store.sandboxes;
        let check = match check_fence(
            collection,
            &mut session,
            ctx.resource_id(),
            ctx.lease.op_fence,
        )
        .await
        .map_err(guarded_error)?
        {
            FenceCheck::StaleFence => Confirmed::StaleFence,
            FenceCheck::Superseded => Confirmed::Superseded,
            FenceCheck::Current => Confirmed::Applied(()),
        };
        let result = if matches!(check, Confirmed::Applied(())) {
            let mut predicate = self.filters(ctx, OpExecPhase::Executing, true)?;
            predicate.insert(
                "$and",
                [doc! {
                    "$expr": { "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"] },
                }],
            );
            self.write_phase_where(
                ctx,
                &mut session,
                predicate,
                doc! { "$set": {
                    RETRY_AT: ready_at_ms, "op_attempt": i64::from(next.attempt),
                } },
            )
            .await?
        } else {
            check
        };
        if !matches!(result, Confirmed::Applied(())) {
            session.abort_guarded().await.map_err(unavailable)?;
            return Ok(result);
        }
        match commit_transaction(&mut session).await {
            CommitOutcome::Committed => Ok(result),
            CommitOutcome::Unknown(error) => {
                let mut predicate = self.filters(&next, OpExecPhase::Executing, true)?;
                predicate.insert(RETRY_AT, ready_at_ms);
                self.store
                    .read_sandbox_operation_commit(&session, predicate, error)
                    .await?;
                Ok(Confirmed::Replayed(()))
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => Err(unavailable(error)),
        }
    }
}
