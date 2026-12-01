use super::*;

mod operation_completion {
    use super::*;
    use crate::sandbox::worker::fenced_timeout::{
        Confirmed, OperationContext, QuiescenceProof, RollbackCause,
    };
    use crate::store::transaction_terminal::GuardedTerminal;
    use cma_am_mongo_primitives::guarded::{
        check_fence, preempt_with_fence, FenceCheck, PreemptionOutcome,
    };
    use layer2_core::sandbox::lifecycle::OpExecPhase;
    use mongodb::bson::{self, Document};

    use super::super::sandbox_save::operation_phase::{
        guarded_error, unavailable, value, MongoSandboxPhases, CAUSE,
    };

    const COMMITTED_PHASE: &str = "op_committed_phase";

    impl MongoSandboxPhases<'_> {
        pub(crate) async fn server_time_ms(&self) -> Result<i64, SandboxStoreError> {
            Ok(self
                .store
                .client
                .database("admin")
                .run_command(doc! { "hello": 1 })
                .await
                .map_err(unavailable)?
                .get_datetime("localTime")
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?
                .timestamp_millis())
        }

        /// Reclaim an expired operation after the acquire path confirms
        /// membership, placement and the receiver epoch.
        pub(crate) async fn claim_expired_operation(
            &self,
            ctx: &OperationContext,
            member: &str,
            epoch: u64,
        ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
            let incumbent = member == ctx.lease.owner_member;
            if member.is_empty()
                || (incumbent && epoch != ctx.owner_epoch)
                || (!incumbent && epoch <= ctx.owner_epoch)
            {
                return Err(SandboxStoreError::InvalidTransaction(
                    "expired operation claim has invalid custody",
                ));
            }
            let now = self.server_time_ms().await?;
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let successor = match self
                .claim_expired_in_session(ctx, member, epoch, now, &mut session)
                .await
            {
                Ok(Confirmed::Applied(successor)) => successor,
                result => {
                    session.abort_guarded().await.map_err(unavailable)?;
                    return result;
                }
            };
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Ok(Confirmed::Applied(successor)),
                CommitOutcome::Unknown(error) => {
                    let filter = self.filters(&successor, successor.lease.phase, true)?;
                    self.store
                        .read_sandbox_operation_commit(&session, filter, error)
                        .await?;
                    Ok(Confirmed::Replayed(successor))
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    Err(unavailable(error))
                }
            }
        }

        async fn claim_expired_in_session(
            &self,
            previous: &OperationContext,
            member: &str,
            epoch: u64,
            now: i64,
            session: &mut mongodb::ClientSession,
        ) -> Result<Confirmed<OperationContext>, SandboxStoreError> {
            let collection = &self.store.sandboxes;
            match check_fence(
                collection,
                session,
                previous.resource_id(),
                previous.lease.op_fence,
            )
            .await
            .map_err(guarded_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let mut filter = self.filters(previous, previous.lease.phase, false)?;
            filter.insert(
                "op_lease.lease_until_ms",
                doc! {
                    "$eq": previous.lease.lease_until_ms, "$lte": now
                },
            );
            filter.insert(
                "$or",
                vec![
                    doc! { "op_retry_at_ms": null },
                    doc! { "op_retry_at_ms": { "$lte": now } },
                ],
            );
            if collection
                .find_one(filter)
                .session(&mut *session)
                .await
                .map_err(unavailable)?
                .is_none()
            {
                return Ok(Confirmed::Superseded);
            }
            let mut successor = previous.clone();
            successor.lease = if member == previous.lease.owner_member {
                previous.lease.reacquire_expired(now)
            } else {
                previous.lease.take_over(member.to_owned(), now)
            }
            .ok_or(SandboxStoreError::InvalidTransaction(
                "expired operation lease cannot advance",
            ))?;
            successor.owner_epoch = epoch;
            let lease = bson::serialize_to_document(&successor.lease)
                .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
            match preempt_with_fence(
                collection,
                session,
                previous.resource_id(),
                lease,
                doc! { "$set": {
                    "owner_epoch": signed(successor.owner_epoch, "owner_epoch")
                        .map_err(SandboxStoreError::Corrupt)?,
                } },
            )
            .await
            .map_err(guarded_error)?
            {
                PreemptionOutcome::Applied { fence } if fence == successor.lease.op_fence => {
                    Ok(Confirmed::Applied(successor))
                }
                PreemptionOutcome::Applied { .. } => Err(SandboxStoreError::Conflict),
                PreemptionOutcome::StaleFence => Ok(Confirmed::StaleFence),
                PreemptionOutcome::Superseded => Ok(Confirmed::Superseded),
            }
        }

        pub(crate) async fn commit_success_phase(
            &self,
            ctx: &OperationContext,
            mutation: Document,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            self.commit_operation_phase(ctx, None, mutation).await
        }

        pub(crate) async fn commit_rollback_phase(
            &self,
            ctx: &OperationContext,
            proof: QuiescenceProof,
            cause: RollbackCause,
            mut mutation: Document,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            if !proof.matches(ctx) {
                return Err(SandboxStoreError::InvalidTransaction(
                    "rollback proof does not match current authority",
                ));
            }
            let changes = mutation.get_document_mut("$set").map_err(|_| {
                SandboxStoreError::InvalidTransaction("rollback publication has no fields")
            })?;
            changes.insert("op_rollback_proof", value(proof.observation())?);
            self.commit_operation_phase(ctx, Some(cause), mutation)
                .await
        }

        async fn commit_operation_phase(
            &self,
            ctx: &OperationContext,
            rollback: Option<RollbackCause>,
            mut mutation: Document,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            let phase = if rollback.is_some() {
                OpExecPhase::FencingRollback
            } else {
                OpExecPhase::Executing
            };
            let fields = mutation.get_document_mut("$set").map_err(|_| {
                SandboxStoreError::InvalidTransaction("phase publication has no fields")
            })?;
            let status = fields
                .get_str("status")
                .ok()
                .filter(|status| *status != self.status)
                .ok_or(SandboxStoreError::InvalidTransaction(
                    "phase publication must leave the operation's in-flight status",
                ))?
                .to_owned();
            if let Ok(record) = fields.get_document_mut("record") {
                record.insert("status", status.clone());
            } else {
                fields.insert("record.status", status.clone());
            }
            let committed_phase = value(&phase)?;
            fields.insert(COMMITTED_PHASE, committed_phase.clone());
            let mut completion_filter = self.filters(ctx, phase, false)?;
            completion_filter.insert("status", status);
            completion_filter.insert(COMMITTED_PHASE, committed_phase);
            if let Some(cause) = rollback {
                completion_filter.insert(CAUSE, value(&cause)?);
                completion_filter.insert(
                    "op_rollback_proof",
                    fields.get("op_rollback_proof").cloned().ok_or(
                        SandboxStoreError::InvalidTransaction("rollback publication has no proof"),
                    )?,
                );
            }
            let mut session = self
                .store
                .client
                .start_session()
                .await
                .map_err(unavailable)?;
            start_transaction(&mut session).await.map_err(unavailable)?;
            let mut result = self
                .apply_operation_phase(ctx, phase, rollback, mutation, &mut session)
                .await;
            if matches!(result, Ok(Confirmed::Superseded)) {
                result = self
                    .store
                    .sandboxes
                    .find_one(completion_filter.clone())
                    .session(&mut session)
                    .await
                    .map_err(unavailable)
                    .map(|row| {
                        if row.is_some() {
                            Confirmed::Replayed(())
                        } else {
                            Confirmed::Superseded
                        }
                    });
            }
            let Ok(Confirmed::Applied(())) = &result else {
                session.abort_guarded().await.map_err(unavailable)?;
                return result;
            };
            let terminal = match commit_transaction(&mut session).await {
                CommitOutcome::Committed => Confirmed::Applied(()),
                CommitOutcome::Unknown(error) => {
                    self.store
                        .read_sandbox_operation_commit(&session, completion_filter, error)
                        .await?;
                    Confirmed::Replayed(())
                }
                CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                    return Err(unavailable(error));
                }
            };
            self.store.sandbox_admitted.notify_one();
            Ok(terminal)
        }

        async fn apply_operation_phase(
            &self,
            ctx: &OperationContext,
            phase: OpExecPhase,
            cause: Option<RollbackCause>,
            mutation: Document,
            session: &mut mongodb::ClientSession,
        ) -> Result<Confirmed<()>, SandboxStoreError> {
            let collection = &self.store.sandboxes;
            match check_fence(collection, session, ctx.resource_id(), ctx.lease.op_fence)
                .await
                .map_err(guarded_error)?
            {
                FenceCheck::StaleFence => return Ok(Confirmed::StaleFence),
                FenceCheck::Superseded => return Ok(Confirmed::Superseded),
                FenceCheck::Current => {}
            }
            let mut predicate = self.filters(ctx, phase, true)?;
            if phase == OpExecPhase::Executing {
                // The effect may arrive before the deadline while its commit
                // queues behind other writes. Phase C still needs a live budget.
                predicate.insert(
                    "$and",
                    [doc! {
                        "$expr": {
                            "$lt": [{ "$toLong": "$$NOW" }, "$op_lease.deadline_at_ms"]
                        }
                    }],
                );
            }
            let Some(current) = collection
                .find_one(predicate)
                .session(&mut *session)
                .await
                .map_err(unavailable)?
            else {
                return Ok(Confirmed::Superseded);
            };
            if let Some(cause) = cause {
                if Self::cause(&current)? != cause {
                    return Err(SandboxStoreError::Conflict);
                }
            }
            self.write_phase(ctx, session, mutation).await
        }
    }
}
use crate::store::transaction_terminal::GuardedTerminal as _;
use layer2_core::sandbox::store::{SandboxTransactionError, SandboxTransactionOutcome};

#[async_trait::async_trait]
impl SandboxTransactionStore for MongoSandboxStore {
    async fn commit(&self, transaction: SandboxTransaction) -> Result<(), SandboxStoreError> {
        Ok(self.commit_with_outcome(transaction).await.map(|_| ())?)
    }

    async fn commit_with_outcome(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<SandboxTransactionOutcome, SandboxTransactionError> {
        let wake = matches!(&transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event_at, .. }
            if sandbox.work.lease.is_none() && sandbox.work.attempts == 0
                && sandbox.work.is_due(event_at)
                && matches!(sandbox.work.step,
                    layer2_core::sandbox::SandboxWorkStep::RunLifecycleOperation
                    | layer2_core::sandbox::SandboxWorkStep::StopAgents))
            || matches!(&transaction,
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. }
            if sandbox.work.lease.is_none()
                && matches!(event, SandboxEventKind::WorkStepFailed {
                    step: layer2_core::sandbox::SandboxWorkStep::ProvisionRuntime,
                    ..
                }))
            || matches!(
                &transaction,
                SandboxTransaction::SaveWorkspaceAndAppend {
                    repository_runtime: Some(_),
                    ..
                }
            );
        let parent_ready = match &transaction {
            SandboxTransaction::SaveSandboxAndAppend { sandbox, event, .. } => {
                sandbox.status == layer2_core::sandbox::SandboxStatus::Active
                    && sandbox.credential.delivered
                    && matches!(event, SandboxEventKind::StatusChanged { from, to }
                        if *from != layer2_core::sandbox::SandboxStatus::Active
                            && *to == layer2_core::sandbox::SandboxStatus::Active)
            }
            SandboxTransaction::SaveWorkspaceAndAppend {
                workspace, event, ..
            } => {
                workspace.status == WorkspaceStatus::Ready
                    && matches!(event, SandboxEventKind::WorkspaceReady { .. })
            }
            _ => false,
        };
        let child_stop_wake = self.missing_runtime_stop_enabled
            && matches!(
                &transaction,
                SandboxTransaction::SaveSandboxAndAppend {
                    event: layer2_core::sandbox::SandboxEventKind::StatusChanged {
                        from: layer2_core::sandbox::SandboxStatus::Retiring,
                        to: layer2_core::sandbox::SandboxStatus::Retiring,
                    },
                    ..
                }
            );
        let stop_wake = self.commit_aggregate_transaction(transaction).await?;
        if child_stop_wake {
            self.agent_admitted.notify_one();
        }
        // The successful return includes positively reconciled ambiguous commits.
        // A hint grants no authority; discovery and claims still use durable state.
        if wake || stop_wake {
            self.sandbox_admitted.notify_one();
        }
        if parent_ready {
            self.agent_admitted.notify_one();
            self.agent_parent_ready.notify_waiters();
            self.access_admitted.notify_one();
        }
        Ok(if stop_wake {
            SandboxTransactionOutcome::RetirementMadeDue
        } else {
            SandboxTransactionOutcome::Applied
        })
    }
}

impl MongoSandboxStore {
    async fn commit_aggregate_transaction(
        &self,
        transaction: SandboxTransaction,
    ) -> Result<bool, SandboxTransactionError> {
        validate_transaction(&transaction)?;
        let mut last_transient = None;
        for attempt in 0..TRANSACTION_ATTEMPTS {
            if attempt > 0 {
                tokio::task::yield_now().await;
            }
            let mut session = match self.client.start_session().await {
                Ok(session) => session,
                Err(error) if is_transient(&error) => {
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(error) => return Err(SandboxStoreError::Unavailable(error.to_string()).into()),
            };
            if let Err(error) = start_transaction(&mut session).await {
                if is_transient(&error) {
                    last_transient = Some(error.to_string());
                    continue;
                }
                return Err(SandboxStoreError::Unavailable(error.to_string()).into());
            }
            let receipt = match apply_transaction(self, &mut session, &transaction).await {
                Ok(receipt) => receipt,
                Err(ApplyError::Domain(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(error.into());
                }
                Err(ApplyError::Driver(error)) if is_transient(&error) => {
                    let _ = session.abort_guarded().await;
                    last_transient = Some(error.to_string());
                    continue;
                }
                Err(ApplyError::Driver(error)) => {
                    let _ = session.abort_guarded().await;
                    return Err(SandboxStoreError::Unavailable(error.to_string()).into());
                }
            };
            if let Err(error) = command_revival::require_current(&transaction) {
                let _ = session.abort_guarded().await;
                return Err(error.into());
            }
            let stop_wake = matches!(&receipt, Receipt::SaveSandbox(_, _, _, Some(_)));
            match commit_transaction(&mut session).await {
                CommitOutcome::Committed => return Ok(stop_wake),
                CommitOutcome::Retry(error) => last_transient = Some(error.to_string()),
                CommitOutcome::Unknown(error) => {
                    let snapshot_time = session.operation_time().ok_or_else(|| {
                        SandboxTransactionError::Unresolved(format!(
                            "sandbox transaction commit remained unknown without an operation time: {error}"
                        ))
                    })?;
                    let commit_error = error.to_string();
                    let unresolved = commit_error.clone();
                    let store = self.clone();
                    return wait_for_reconciliation("sandbox transaction", async move {
                        if reconcile(&store, &transaction, &receipt, snapshot_time)
                            .await
                            .map_err(|error| {
                                SandboxTransactionError::Unresolved(error.to_string())
                            })?
                        {
                            Ok(stop_wake)
                        } else {
                            Err(SandboxTransactionError::Unresolved(format!(
                                "sandbox transaction commit remained unknown: {unresolved}"
                            )))
                        }
                    })
                    .await
                    .map_err(|deadline| {
                        SandboxTransactionError::Unresolved(format!(
                            "{deadline}; ambiguous commit: {commit_error}"
                        ))
                    })?;
                }
                CommitOutcome::Failed(error) => {
                    return Err(SandboxTransactionError::Unresolved(error.to_string()));
                }
            }
        }
        Err(SandboxTransactionError::Aborted(format!(
            "sandbox transaction exhausted its retry budget: {}",
            last_transient.unwrap_or_else(|| "no driver result".into())
        )))
    }
}
