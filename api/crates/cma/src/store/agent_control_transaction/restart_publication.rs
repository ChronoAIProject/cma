//! Atomically publish the restart and any terminal event from the original Stop.
use crate::store::agent_control_lineage::fence_claimed_control_lineage;

use crate::store::agent_control_attempt::{Body, BodyError, Completion, Stage};

pub(in crate::store) use super::restart_receipt::RecordedRestart;
use super::{
    load_control_snapshot, signed, ApplyError, DOCUMENT_SCHEMA_VERSION,
};
use crate::store::agent_log_segments::transaction_scope::StoreScope;
use crate::store::{
    agent_log_integrity::{
        carry_integrity_for_revision, prepare_append, scan_complete_log_with_policy,
        trusted_summary_at_head, IntegrityFailurePolicy, LogSummary, SemanticCheckpoint,
        TransactionLogError, INTEGRITY_FIELD,
    },
    agent_log_segments::{
        read_format,
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput},
    },
    agent_log_telemetry::ScanCaller,
    sandbox_mongo::{record_bson, MongoSandboxStore},
    work_publication,
};
use layer2_core::sandbox::{store::SandboxStoreError, Agent, AgentLogKind};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    ClientSession,
};

#[path = "publication_error.rs"]
mod error;
pub(in crate::store) use error::PublicationError;

async fn legacy_summary(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    if let Some(summary) = trusted_summary_at_head(store.logs(), current, row, session)
        .await?
        .filter(|summary| {
            summary
                .semantic()
                .is_some_and(|checkpoint| checkpoint.valid)
        })
    {
        return Ok(summary);
    }
    let mut entries = Vec::new();
    let summary = scan_complete_log_with_policy(
        ScanCaller::RecoveryProof,
        store,
        &current.id,
        current.conversation.last_seq,
        session,
        IntegrityFailurePolicy::ReportOnly,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    let semantic = SemanticCheckpoint::from_entries(current, &entries)?;
    Ok(summary.with_semantic(semantic))
}

pub(in crate::store) async fn record<'session>(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError> {
    let recorded = record_in_scope(store, &mut scope, row, input, update)
        .await
        .map_err(PublicationError::into_control)?;
    Ok((recorded, scope.release()))
}

pub(in crate::store) async fn record_in_scope(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    if input
        .logs
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }))
    {
        scope
            .settle_owner_stop_budget(store, input.current, &input.operation.appended_at)
            .await?;
    }
    if read_format(row)?.is_some() {
        let recorded = writer_commit::publish_existing(store.logs(), scope, input, update).await?;
        return Ok(Some(RecordedRestart::Segmented(Box::new(recorded))));
    }
    scope
        .record_legacy_agent_control(store, row, input, update)
        .await
}

pub(in crate::store) async fn record_legacy(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    row: &Document,
    input: PublicationInput<'_>,
    mut update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    let interruption = if !input.logs.is_empty() {
        let summary = legacy_summary(store, input.current, row, session).await?;
        let checkpoint = summary
            .semantic()
            .ok_or(PublicationError::LegacyTurnUnsettled)?;
        let semantic = checkpoint.after_append(input.logs, input.next)?;
        if !semantic.valid {
            return Err(PublicationError::LegacyTurnUnsettled);
        }
        let prepared = prepare_append(
            input.current,
            &summary,
            input.logs,
            input.next.revision,
            semantic,
            input.capacity,
        )?;
        update.fields.insert(INTEGRITY_FIELD, prepared.integrity);
        update.fields.insert(
            "last_seq",
            signed(input.next.conversation.last_seq, "agent log sequence")
                .map_err(SandboxStoreError::Corrupt)?,
        );
        Some(prepared.documents)
    } else {
        carry_integrity_for_revision(row, input.current, input.next, &mut update.fields)?;
        None
    };
    update
        .filter
        .insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    let filter = work_publication::for_collection(&store.agents, update.filter)
        .map_err(mongodb::error::Error::custom)
        .map_err(TransactionLogError::Driver)?;
    let applied = store
        .agents
        .update_one(filter, doc! {"$set": update.fields})
        .session(&mut *session)
        .await
        .map_err(TransactionLogError::Driver)?;
    if applied.matched_count != 1 {
        return Err(PublicationError::LegacyConflict);
    }
    let Some(documents) = interruption else {
        return Ok(None);
    };
    for document in documents {
        store
            .agent_log
            .clone_with_type::<RawDocumentBuf>()
            .insert_one(document)
            .session(&mut *session)
            .await
            .map_err(TransactionLogError::Driver)?;
    }
    Ok(Some(RecordedRestart::Legacy(input.logs.to_vec())))
}

pub(in crate::store) async fn record_numbered<'session>(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError> {
    let recorded = record_numbered_in_scope(store, &mut scope, row, input, update)
        .await
        .map_err(PublicationError::into_control)?;
    Ok((recorded, scope.release()))
}

pub(in crate::store) async fn record_numbered_in_scope(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    if input
        .logs
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }))
    {
        scope
            .settle_owner_stop_budget(store, input.current, &input.operation.appended_at)
            .await?;
    }
    if read_format(row)?.is_some() {
        let recorded = writer_commit::publish_existing(store.logs(), scope, input, update).await?;
        return Ok(Some(RecordedRestart::Segmented(Box::new(recorded))));
    }
    record_numbered_legacy(store, scope.session(), row, input, update).await
}

async fn numbered_legacy_summary(
    store: &MongoSandboxStore,
    current: &Agent,
    row: &Document,
    session: &mut ClientSession,
) -> Result<LogSummary, TransactionLogError> {
    use cma_core_store::operation_rules::control_publication_rules::{
        legacy_summary as summary_plan, LegacySummary,
    };
    let retained = trusted_summary_at_head(store.logs(), current, row, session).await?;
    let plan = summary_plan(retained.as_ref().map(|summary| {
        (
            summary,
            summary.semantic().map(|checkpoint| checkpoint.valid),
        )
    }));
    if let LegacySummary::Use(_) = plan {
        if let Some(summary) = retained {
            return Ok(summary);
        }
    }
    let mut entries = Vec::new();
    let summary = scan_complete_log_with_policy(
        ScanCaller::RecoveryProof,
        store,
        &current.id,
        current.conversation.last_seq,
        session,
        IntegrityFailurePolicy::ReportOnly,
        |entry| {
            entries.push(entry);
            Ok(())
        },
    )
    .await?;
    let semantic = SemanticCheckpoint::from_entries(current, &entries)?;
    Ok(summary.with_semantic(semantic))
}

async fn record_numbered_legacy(
    store: &MongoSandboxStore,
    session: &mut ClientSession,
    row: &Document,
    input: PublicationInput<'_>,
    mut update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    use cma_core_store::operation_rules::control_publication_rules::{
        legacy_write_step, LegacyWriteStep,
    };

    let logs = !input.logs.is_empty();
    let mut checked_history = None;
    let mut documents = Vec::new();
    let mut semantic = None;
    let mut prepared = false;
    let mut matched = None;
    let mut inserted = false;
    loop {
        match legacy_write_step(logs, semantic, prepared, matched, inserted) {
            LegacyWriteStep::LoadSummary => {
                let summary = numbered_legacy_summary(store, input.current, row, session).await?;
                let next = summary
                    .semantic()
                    .map(|checkpoint| checkpoint.after_append(input.logs, input.next))
                    .transpose()?;
                checked_history = next.map(|checkpoint| (summary, checkpoint));
                semantic = Some(
                    checked_history
                        .as_ref()
                        .is_some_and(|(_, checkpoint)| checkpoint.valid),
                );
            }
            LegacyWriteStep::PrepareHistory => {
                let Some((summary, checkpoint)) = checked_history.take() else {
                    return Err(PublicationError::LegacyTurnUnsettled);
                };
                let append = prepare_append(
                    input.current,
                    &summary,
                    input.logs,
                    input.next.revision,
                    checkpoint,
                    input.capacity,
                )?;
                update.fields.insert(INTEGRITY_FIELD, append.integrity);
                update.fields.insert(
                    "last_seq",
                    signed(input.next.conversation.last_seq, "agent log sequence")
                        .map_err(SandboxStoreError::Corrupt)?,
                );
                documents = append.documents;
                prepared = true;
            }
            LegacyWriteStep::CarryIntegrity => {
                carry_integrity_for_revision(row, input.current, input.next, &mut update.fields)?;
                prepared = true;
            }
            LegacyWriteStep::WriteRow => {
                let mut filter = std::mem::take(&mut update.filter);
                filter.insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
                let filter = work_publication::for_collection(&store.agents, filter)
                    .map_err(mongodb::error::Error::custom)
                    .map_err(TransactionLogError::Driver)?;
                let applied = store
                    .agents
                    .update_one(filter, doc! {"$set": std::mem::take(&mut update.fields)})
                    .session(&mut *session)
                    .await
                    .map_err(TransactionLogError::Driver)?;
                matched = Some(applied.matched_count);
            }
            LegacyWriteStep::InsertHistory => {
                for document in documents.drain(..) {
                    store
                        .agent_log
                        .clone_with_type::<RawDocumentBuf>()
                        .insert_one(document)
                        .session(&mut *session)
                        .await
                        .map_err(TransactionLogError::Driver)?;
                }
                inserted = true;
            }
            LegacyWriteStep::Published => {
                return Ok(Some(RecordedRestart::Legacy(input.logs.to_vec())));
            }
            LegacyWriteStep::RowOnly => return Ok(None),
            LegacyWriteStep::Unsettled => return Err(PublicationError::LegacyTurnUnsettled),
            LegacyWriteStep::Conflict => return Err(PublicationError::LegacyConflict),
        }
    }
}

/// Receiver authority reserved before issuing a rollback Stop. Admission of a
/// successor control compares this witness and advances above its authority.
pub(in crate::store) const RESTART_ROLLBACK_STOP: &str = "restart_rollback_stop";
pub(in crate::store) const RESTART_ROLLBACK_RESERVATION: &str = "restart_rollback_reservation";

pub(super) fn rollback_db_error(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl MongoSandboxStore {
    pub(crate) async fn finish_scoped_restart_rollback(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        acknowledgement: &crate::sandbox::agent_process_proof::DurableAgentControlReceipt,
        at: &str,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::{
            agent_control_lineage::matches_retained_runtime, agents::agent_replacement_fields,
        };
        use cma_am_mongo_primitives::guarded::{
            check_fence, lifecycle_admission_filter, FenceCheck, TransitionOutcome,
        };
        use cma_core_store::operation_rules::restart_rollback_rules::{
            rollback_evidence, rollback_read, stopped_row, RollbackEvidence, RollbackIdentity,
            RollbackRead, RollbackRuntime,
        };
        use cma_operation_runner::fenced_timeout::restart_rollback_rules::{
            rollback_step, RollbackFacts, RollbackFence, RollbackStep,
        };
        use layer2_core::sandbox::{
            lifecycle::{MajorOpKind, OpExecPhase},
            store::{AgentControlTarget, AgentRestartAcceptance},
            AgentStatus, AgentStopReason, SandboxEventKind,
        };

        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::FencingRollback
            || layer2_core::seconds_from_rfc3339(at).is_none()
        {
            return Err(SandboxStoreError::Conflict);
        }
        let DurableAgentControlReceipt::Stop {
            provenance,
            response,
        } = acknowledgement
        else {
            return Err(SandboxStoreError::Conflict);
        };
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartRollbackSettle,
                (self, agent, lease, acknowledgement, at, provenance, response),
                |inputs, scope| {
                    let &(store, agent, lease, acknowledgement, at, provenance, response) = inputs;
                    Box::pin(async move {
                        let tx = scope.release();
                        let fence = match check_fence(
                            &store.agents, tx, agent.id.as_str(), lease.op_fence,
                        ).await? {
                            FenceCheck::Current => RollbackFence::Current,
                            FenceCheck::StaleFence => RollbackFence::Stale,
                            FenceCheck::Superseded => RollbackFence::Superseded,
                        };
                        let mut facts = RollbackFacts::<Document, Document> {
                            fence: Some(fence), owner_fenced: false, current: None, confirmed: None,
                            lineage_fenced: false, stopped: None, written: None, event_written: false,
                        };
                        match rollback_step(&facts) {
                            RollbackStep::FenceOwner => store.fence_agent_effect_transaction(&agent.id, tx).await?,
                            RollbackStep::Stale => return Ok(Body::Unchanged(TransitionOutcome::StaleFence)),
                            _ => return Ok(Body::Unchanged(TransitionOutcome::Superseded)),
                        }
                        facts.owner_fenced = true;
                        let current = load_control_snapshot(store, &AgentControlTarget::from(agent), tx, false)
                            .await
                            .map_err(rollback_lineage_error)?;
                        facts.current = Some(super::same_agent_with_renewed_lease(&current.agent, agent, lease));
                        if !matches!(rollback_step(&facts), RollbackStep::ConfirmStop) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        let reservation = current
                            .row
                            .get_document(RESTART_ROLLBACK_RESERVATION)
                            .map_err(|_| SandboxStoreError::Conflict)?;
                        let active: AgentRestartAcceptance = mongodb::bson::deserialize_from_bson(
                            current
                                .row
                                .get(super::restart::ACTIVE_RESTART_FIELD)
                                .ok_or(SandboxStoreError::Conflict)?
                                .clone(),
                        )
                        .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
                        let source = active.source.ok_or(SandboxStoreError::Conflict)?;
                        let original = lease.originating_fence();
                        let key = lease
                            .effect_keys(agent.id.as_str())
                            .supervisor_operation_key(RESTART_ROLLBACK_STOP);
                        let fence = signed(lease.op_fence, "Restart fence").map_err(SandboxStoreError::Corrupt)?;
                        let authority = signed(response.authority_fence, "Restart receiver authority")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let runtime = source.runtime();
                        let expected = RollbackIdentity {
                            operation: &lease.op_id,
                            effect: key.as_str(),
                            agent: agent.id.as_str(),
                            workspace: agent.workspace_id.as_str(),
                            original, writer: lease.op_fence, signed_writer: fence, signed_authority: authority,
                            runtime: RollbackRuntime {
                                sandbox: runtime.sandbox_id.as_str(), generation: runtime.generation,
                                boot: &runtime.boot_id, home: &runtime.home_identity,
                            },
                            worktree: source.worktree_revision,
                            conversation: &source.conversation_id,
                        };
                        let observed = RollbackEvidence {
                            active_operation: &active.operation_id,
                            reserved_operation: reservation.get_str("operation_id").ok(),
                            reserved_effect: reservation.get_str("action_key").ok(),
                            reserved_writer: reservation.get_i64("write_fence").ok(),
                            reserved_authority: reservation.get_i64("authority_fence").ok(),
                            authority: response.authority_fence,
                            live: response.receipt.live_processes,
                            slot: response.receipt.slot.as_str(),
                            effect: &response.receipt.rt_op_id,
                            original: provenance.originating_fence,
                            workspace: provenance.workspace_id.as_deref(),
                            runtime: RollbackRuntime {
                                sandbox: &provenance.runtime.sandbox_id,
                                generation: provenance.runtime.generation,
                                boot: &provenance.runtime.boot_id,
                                home: &provenance.runtime.home_identity,
                            },
                            retained_runtime: matches_retained_runtime(&current.sandbox, runtime),
                            worktree: current.worktree.revision,
                            conversation: agent.conversation.conversation_id.as_deref(),
                        };
                        if !rollback_evidence(expected, observed) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        facts.confirmed = Some(reservation);
                        if matches!(rollback_step(&facts), RollbackStep::FenceParents) {
                            fence_claimed_control_lineage(store, &current, &lease.op_id, tx)
                                .await
                                .map_err(rollback_lineage_error)?;
                            facts.lineage_fenced = true;
                        }

                        let plan = stopped_row(agent.revision, response.authority_fence, at)
                            .ok_or(SandboxStoreError::Conflict)?;
                        let mut stopped = agent.clone();
                        stopped.status = AgentStatus::Stopped;
                        stopped.stop_reason = Some(AgentStopReason::Owner);
                        stopped.requested_stop_reason = None;
                        stopped.stopped_at = Some(plan.stopped_at.into());
                        stopped.updated_at = plan.updated_at.into();
                        stopped.work.settle(plan.updated_at.into());
                        stopped.hydrate_operation_fence(plan.authority);
                        if plan.clear_debt {
                            stopped.work.cleanup_debt.clear();
                        }
                        stopped.revision = plan.revision;
                        let mut fields = agent_replacement_fields(&stopped)?;
                        carry_integrity_for_revision(&current.row, agent, &stopped, &mut fields)?;
                        let settled = doc! {
                            "operation_id": &lease.op_id,
                            "op_fence": authority,
                            "observation_generation": signed(stopped.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                        };
                        fields.insert("agent_settled_operation", &settled);
                        let witness = doc! {
                            "reservation": reservation.clone(),
                            "receipt": record_bson(acknowledgement).map_err(SandboxStoreError::Corrupt)?,
                            "conversation_id": source.conversation_id,
                            "completed_at": at,
                        };
                        fields.insert("agent_restart_rollback_finality", &witness);
                        fields.insert("op_lease.op_fence", authority);
                        fields.insert(
                            "op_lease.admitted_fence",
                            signed(original, "original Restart fence").map_err(SandboxStoreError::Corrupt)?,
                        );
                        let mut predicate = doc! {
                            "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                            RESTART_ROLLBACK_RESERVATION: reservation.clone(),
                        };
                        let lease_min = super::insert_renewed_lease_filter(&mut predicate, lease)?;
                        predicate.insert(
                            "$expr",
                            doc! {"$and": [
                                {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                                lease_min,
                            ]},
                        );
                        let filter = lifecycle_admission_filter(
                            agent.id.as_str(),
                            Some(lease.op_fence),
                            "restarting",
                            predicate,
                        )?;
                        let mut unset = Document::new();
                        for field in plan.unset {
                            unset.insert(field, "");
                        }
                        let update = doc! {"$set": fields, "$unset": unset};
                        facts.stopped = Some(&update);
                        let RollbackStep::Write(update) = rollback_step(&facts) else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        let result = store.agents.update_one(filter, update.clone()).session(&mut *tx).await?;
                        facts.written = Some(result.matched_count == 1);
                        if !matches!(rollback_step(&facts), RollbackStep::AppendEvent) {
                            return Ok(Body::Unchanged(TransitionOutcome::Superseded));
                        }
                        use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
                        append_in_transaction(
                            store,
                            tx,
                            &agent.sandbox_id,
                            at.into(),
                            SandboxEventKind::AgentStatusChanged {
                                agent_id: agent.id.clone(),
                                from: AgentStatus::Restarting,
                                to: AgentStatus::Stopped,
                            },
                        )
                        .await
                        .map_err(|error| match error {
                            TransactionEventError::Domain(error) => error.into(),
                            TransactionEventError::Driver(error) => BodyError::from(error),
                        })?;
                        facts.event_written = true;
                        if !matches!(rollback_step(&facts), RollbackStep::Settled(_)) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        Ok(Body::Write((authority, settled, witness)))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed(_) => Ok(TransitionOutcome::Applied),
            Completion::Unknown {
                write: (authority, settled, witness),
                operation_time,
                ..
            } => {
                let unconfirmed = || {
                    SandboxStoreError::Unavailable(
                        "Restart rollback settlement is unconfirmed".into(),
                    )
                };
                let RollbackRead::Read {
                    agent,
                    fence,
                    status,
                    operation,
                    finality,
                } = rollback_read(agent.id.as_str(), authority, &settled, &witness, None)
                else {
                    return Err(SandboxStoreError::Conflict);
                };
                let found = cma_kit_mongo::guarded::read_after_unknown_commit(
                    &self.client,
                    &self.agents,
                    operation_time,
                    doc! {
                        "_id": agent, "status": status,
                        "op_lease.op_fence": fence,
                        "agent_settled_operation": operation.clone(),
                        "agent_restart_rollback_finality": finality.clone(),
                    },
                    std::time::Duration::from_millis(layer2_core::agent_ownership::STORE_DEADLINE_MS),
                )
                .await
                .map_err(rollback_db_error)?;
                match rollback_read(agent, fence, operation, finality, Some(found.is_some())) {
                    RollbackRead::Applied => Ok(TransitionOutcome::Applied),
                    _ => Err(unconfirmed()),
                }
            }
        }
    }
}

fn rollback_lineage_error(error: super::LineageError) -> BodyError {
    match error {
        super::LineageError::Driver(error) => error.into(),
        super::LineageError::Domain(_) => SandboxStoreError::Conflict.into(),
        super::LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail).into(),
    }
}
