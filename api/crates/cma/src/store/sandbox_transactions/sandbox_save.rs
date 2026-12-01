//! Commit one fenced Sandbox state transition with its ledger event.
use super::*;
use crate::store::retirement_stop_wake;
use layer2_core::sandbox::{agent_io::CommandRevivalAuthorization, Sandbox};

pub(in crate::store) mod operation_phase {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, RollbackCause, TimeoutPersistence,
    };
    use crate::store::sandboxes::sandbox_phase_filter;
    use crate::store::transaction_terminal::GuardedTerminal;
    use cma_am_mongo_primitives::guarded::{check_fence, FenceCheck, GuardedWriteError};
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
            if collection
                .find_one(ready)
                .session(&mut *session)
                .await
                .map_err(unavailable)?
                .is_none()
            {
                return Ok(Confirmed::Superseded);
            }
            // This transaction writes the same document it checked. A concurrent
            // custody or phase change conflicts even when it preserves the fence.
            let result = self
                .write_phase(
                    ctx,
                    session,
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

        pub(in crate::store::sandbox_transactions) async fn write_phase(
            &self,
            ctx: &OperationContext,
            session: &mut ClientSession,
            mutation: Document,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            cma_am_mongo_primitives::guarded_update!(
                &self.store.sandboxes,
                session,
                ctx.resource_id(),
                ctx.lease.op_fence,
                self.status,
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
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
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
            next.attempt =
                ctx.attempt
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
                match self
                    .read_phase(ctx, OpExecPhase::Executing, Some(&mut session))
                    .await?
                {
                    Some(_) => {
                        self.write_phase(
                            ctx,
                            &mut session,
                            doc! { "$set": {
                                RETRY_AT: ready_at_ms, "op_attempt": i64::from(next.attempt),
                            } },
                        )
                        .await?
                    }
                    None => Confirmed::Superseded,
                }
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
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            }
        }
    }
}

pub(super) async fn apply(
    store: &MongoSandboxStore,
    session: &mut mongodb::ClientSession,
    revival: (
        Option<&CommandRevivalAuthorization>,
        Option<&layer3_adapter::ReleasedRuntime>,
    ),
    expected_revision: u64,
    sandbox: &Sandbox,
    event_at: &str,
    event: &SandboxEventKind,
) -> Result<Receipt, ApplyError> {
    let next = expected_revision
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::Conflict))?;
    if sandbox.revision != next {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    let aggregate = store
        .sandboxes
        .find_one(crate::store::work_schema::query(doc! {
            "_id": sandbox.id.as_str(),
            "document_schema_version": DOCUMENT_SCHEMA_VERSION,
        }))
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    let Some(aggregate) = aggregate else {
        let exists = store
            .sandboxes
            .find_one(doc! { "_id": sandbox.id.as_str() })
            .projection(doc! { "_id": 1 })
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?
            .is_some();
        return Err(ApplyError::Domain(if exists {
            SandboxStoreError::Conflict
        } else {
            SandboxStoreError::NotFound
        }));
    };
    let current = read_sandbox(&aggregate).map_err(ApplyError::Domain)?;
    if current.revision != expected_revision
        || current.lifecycle.runtime_image_origin != sandbox.lifecycle.runtime_image_origin
    {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    crate::store::native_retirement_action::preserve_custody(&aggregate, &current, sandbox)
        .map_err(ApplyError::Domain)?;
    current
        .validate_retirement_archive_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    channel_reuse::require(store, &current, sandbox, session).await?;
    if revival.0.is_none() && current.runtime_update_request() != sandbox.runtime_update_request() {
        if let (Some(release), Some(lane)) = (revival.1, current.managed_runtime_lane()) {
            store
                .fence_released_admission(release, lane, session)
                .await
                .map_err(ApplyError::Domain)?;
        }
    }
    let revival_receipt =
        command_revival::fence(store, session, revival, sandbox, event_at, event).await?;
    current
        .validate_service_access_transaction(sandbox, event, event_at)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_unpublished_recovery_save(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_checkpoint_capture_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    layer2_core::sandbox::ProvisioningExecution::validate_successor(
        current.work.execution,
        sandbox.work.execution,
    )
    .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    current
        .validate_runtime_generation_successor(sandbox)
        .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?;
    let previous = aggregate
        .get_i64("last_seq")
        .map_err(|error| ApplyError::Domain(SandboxStoreError::Corrupt(error.to_string())))
        .and_then(|value| {
            unsigned(value, "sandbox event sequence")
                .map_err(SandboxStoreError::Corrupt)
                .map_err(ApplyError::Domain)
        })?;
    let seq = previous
        .checked_add(1)
        .ok_or(ApplyError::Domain(SandboxStoreError::SequenceConflict))?;
    let activation = crate::store::fresh_machine_origin::activate(
        store, &current, sandbox, event, event_at, session,
    )
    .await?;
    let sandbox = activation.as_ref().unwrap_or(sandbox);
    let retirement_due =
        retirement_stop_wake::retry_due(store, &aggregate, &current, sandbox, event, event_at);
    let mut adjusted = std::borrow::Cow::Borrowed(sandbox);
    if let Some(wake) = &retirement_due {
        wake.apply(adjusted.to_mut());
    }
    let sandbox = adjusted.as_ref();
    let mut fields = sandbox_replacement_fields(sandbox).map_err(ApplyError::Domain)?;
    let (origin_type, origin_launch_id, origin_operation_id) =
        sandbox_origin_fields(sandbox).map_err(ApplyError::Domain)?;
    fields.insert(
        "last_seq",
        signed(seq, "sandbox event sequence")
            .map_err(SandboxStoreError::Corrupt)
            .map_err(ApplyError::Domain)?,
    );
    let mut update = crate::store::work_lease_update::replacement(fields);
    if aggregate.contains_key(retirement_stop_wake::LEASE_WAKE)
        && current.work.lease.as_ref().map(|lease| lease.fence)
            != sandbox.work.lease.as_ref().map(|lease| lease.fence)
    {
        update.push(doc! { "$unset": retirement_stop_wake::LEASE_WAKE });
    }
    let advanced = store
        .sandboxes
        .update_one(
            crate::store::work_schema::query(
                crate::store::work_publication::sandbox(
                    doc! {
                        "_id": sandbox.id.as_str(),
                        "document_schema_version": DOCUMENT_SCHEMA_VERSION,
                        "channel_reuse_cleanup_execution": { "$exists": false },
                        "revision": signed(expected_revision, "expected sandbox revision")
                            .map_err(|_| ApplyError::Domain(SandboxStoreError::Conflict))?,
                        "last_seq": signed(previous, "sandbox event sequence")
                            .map_err(SandboxStoreError::Corrupt)
                            .map_err(ApplyError::Domain)?,
                        "origin_type": origin_type, "origin_launch_id": origin_launch_id,
                        "origin_operation_id": origin_operation_id,
                    },
                    sandbox.id.as_str(),
                )
                .map_err(ApplyError::Domain)?,
            ),
            update,
        )
        .session(&mut *session)
        .await
        .map_err(classify_write)?;
    if advanced.matched_count != 1 {
        return Err(ApplyError::Domain(SandboxStoreError::Conflict));
    }
    super::missing_runtime_stop_wake::after_resume(
        store, session, &current, sandbox, event_at, event,
    )
    .await?;
    let event = SandboxEvent {
        sandbox_id: sandbox.id.clone(),
        seq,
        appended_at: event_at.to_owned(),
        kind: event.clone(),
    };
    store
        .sandbox_events
        .insert_one(event_document(&event).map_err(ApplyError::Domain)?)
        .session(&mut *session)
        .await
        .map_err(classify_sequence_write)?;
    crate::store::sandbox_usage::lifecycle_event(store, session, &event, Some(expected_revision))
        .await?;
    Ok(Receipt::SaveSandbox(
        event,
        revival_receipt,
        activation.is_some(),
        retirement_due.map(Box::new),
    ))
}
