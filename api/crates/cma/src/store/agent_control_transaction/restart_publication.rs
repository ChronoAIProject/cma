//! Atomically publish the restart and any terminal event from the original Stop.

use super::{
    commit_transaction, fence_control_lineage, load_control_snapshot, signed, start_transaction,
    store_error, unavailable, unknown_control, ApplyError, CommitOutcome, DOCUMENT_SCHEMA_VERSION,
};
use crate::store::transaction_terminal::GuardedTerminal as _;
use crate::store::{
    agent_log::{log_id, read_entry},
    agent_log_integrity::{
        carry_integrity_for_revision, prepare_append, trusted_summary_at_head, TransactionLogError,
        INTEGRITY_FIELD,
    },
    agent_log_segments::{
        read_format,
        transaction_scope::TransactionScope,
        writer_commit::{self, AggregateUpdate, PublicationInput, Recorded},
    },
    sandbox_mongo::{record_bson, MongoSandboxStore},
    work_publication,
};
use layer2_core::sandbox::{
    store::{AgentControlStoreError, SandboxStoreError},
    Agent, AgentLogEntry, AgentLogKind,
};
use mongodb::{
    bson::{doc, Document, RawDocumentBuf},
    options::ReadConcern,
    ClientSession,
};

pub(super) enum RecordedRestart {
    Segmented(Box<Recorded>),
    Legacy(Vec<AgentLogEntry>),
}

impl RecordedRestart {
    pub(super) async fn verify(
        &self,
        store: &MongoSandboxStore,
        session: &mut ClientSession,
    ) -> Result<(), AgentControlStoreError> {
        let matches = match self {
            Self::Segmented(publication) => publication
                .matches(store, session)
                .await
                .map_err(store_error)?,
            Self::Legacy(entries) => {
                for entry in entries {
                    let row = store
                        .agent_log
                        .find_one(doc! {"_id": log_id(&entry.agent_id, entry.seq)})
                        .read_concern(ReadConcern::snapshot())
                        .session(&mut *session)
                        .await
                        .map_err(unavailable)?;
                    if row
                        .as_ref()
                        .map(read_entry)
                        .transpose()
                        .map_err(store_error)?
                        .as_ref()
                        != Some(entry)
                    {
                        return Err(unknown_control("restart publication is absent"));
                    }
                }
                true
            }
        };
        if !matches {
            return Err(unknown_control("restart publication is absent"));
        }
        Ok(())
    }
}

pub(super) async fn record<'session>(
    store: &MongoSandboxStore,
    mut scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    mut update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError> {
    if input
        .logs
        .iter()
        .any(|entry| matches!(entry.kind, AgentLogKind::TurnInterrupted { .. }))
    {
        scope
            .settle_owner_stop_budget(store, input.current, &input.operation.appended_at)
            .await
            .map_err(log_error)?;
    }
    if read_format(row).map_err(domain_error)?.is_some() {
        let recorded = writer_commit::publish_existing(store, &mut scope, input, update)
            .await
            .map_err(log_error)?;
        return Ok((
            Some(RecordedRestart::Segmented(Box::new(recorded))),
            scope.release(),
        ));
    }

    let session = scope.release();
    let interruption = if !input.logs.is_empty() {
        let summary = trusted_summary_at_head(store, input.current, row, session)
            .await
            .map_err(log_error)?
            .ok_or(ApplyError::Domain(
                AgentControlStoreError::RestartTurnUnsettled,
            ))?;
        let checkpoint = summary.semantic().ok_or(ApplyError::Domain(
            AgentControlStoreError::RestartTurnUnsettled,
        ))?;
        let semantic = checkpoint
            .after_append(input.logs, input.next)
            .map_err(domain_error)?;
        if !semantic.valid {
            return Err(ApplyError::Domain(
                AgentControlStoreError::RestartTurnUnsettled,
            ));
        }
        let prepared = prepare_append(
            input.current,
            &summary,
            input.logs,
            input.next.revision,
            semantic,
            input.capacity,
        )
        .map_err(domain_error)?;
        update.fields.insert(INTEGRITY_FIELD, prepared.integrity);
        update.fields.insert(
            "last_seq",
            signed(input.next.conversation.last_seq, "agent log sequence")
                .map_err(SandboxStoreError::Corrupt)
                .map_err(domain_error)?,
        );
        Some(prepared.documents)
    } else {
        carry_integrity_for_revision(row, input.current, input.next, &mut update.fields)
            .map_err(domain_error)?;
        None
    };
    update
        .filter
        .insert("document_schema_version", DOCUMENT_SCHEMA_VERSION);
    let filter = work_publication::for_collection(&store.agents, update.filter)
        .map_err(mongodb::error::Error::custom)
        .map_err(ApplyError::Driver)?;
    let applied = store
        .agents
        .update_one(filter, doc! {"$set": update.fields})
        .session(&mut *session)
        .await
        .map_err(ApplyError::Driver)?;
    if applied.matched_count != 1 {
        return Err(ApplyError::Domain(AgentControlStoreError::Conflict));
    }
    let Some(documents) = interruption else {
        return Ok((None, session));
    };
    for document in documents {
        store
            .agent_log
            .clone_with_type::<RawDocumentBuf>()
            .insert_one(document)
            .session(&mut *session)
            .await
            .map_err(ApplyError::Driver)?;
    }
    Ok((Some(RecordedRestart::Legacy(input.logs.to_vec())), session))
}

fn domain_error(error: SandboxStoreError) -> ApplyError {
    ApplyError::Domain(match error {
        SandboxStoreError::AgentLogCapacityExceeded => AgentControlStoreError::RestartTurnUnsettled,
        other => store_error(other),
    })
}

fn log_error(error: TransactionLogError) -> ApplyError {
    match error {
        TransactionLogError::Driver(error) => ApplyError::Driver(error),
        TransactionLogError::Domain(error) => domain_error(error),
    }
}

/// Receiver authority reserved before issuing a rollback Stop. Admission of a
/// successor control compares this witness and advances above its authority.
pub(in crate::store) const RESTART_ROLLBACK_STOP: &str = "restart_rollback_stop";
pub(in crate::store) const RESTART_ROLLBACK_RESERVATION: &str = "restart_rollback_reservation";

impl MongoSandboxStore {
    pub(crate) async fn reserve_scoped_restart_rollback(
        &self,
        agent: &Agent,
        lease: &layer2_core::sandbox::lifecycle::ActiveOpLease,
        cause: Option<crate::sandbox::worker::fenced_timeout::RollbackCause>,
    ) -> Result<cma_am_mongo_primitives::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::worker::fenced_timeout::RollbackCause;
        use cma_am_mongo_primitives::guarded::{transition_with_fence_where, TransitionOutcome};
        use layer2_core::sandbox::lifecycle::{MajorOpKind, OpExecPhase};

        if lease.op_kind != MajorOpKind::RestartAgent {
            return Err(SandboxStoreError::Conflict);
        }
        let deadline = match (lease.phase, cause) {
            (OpExecPhase::Executing, Some(RollbackCause::Deadline)) => {
                doc! {"$lte": ["$op_lease.deadline_at_ms", {"$toLong": "$$NOW"}]}
            }
            (OpExecPhase::Executing, Some(RollbackCause::EffectRefused))
            | (OpExecPhase::FencingRollback, None) => doc! {"$literal": true},
            _ => return Err(SandboxStoreError::Conflict),
        };
        let higher = lease
            .op_fence
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let fence = signed(lease.op_fence, "Restart fence").map_err(SandboxStoreError::Corrupt)?;
        let reservation = doc! {
            "operation_id": &lease.op_id,
            "originating_fence": signed(lease.originating_fence(), "original Restart fence")
                .map_err(SandboxStoreError::Corrupt)?,
            "write_fence": fence,
            "authority_fence": signed(higher, "Restart rollback authority")
                .map_err(SandboxStoreError::Corrupt)?,
            "action_key": lease.effect_keys(agent.id.as_str()).supervisor_operation_key(RESTART_ROLLBACK_STOP).as_str(),
        };
        let mut tx = self
            .client
            .start_session()
            .await
            .map_err(rollback_db_error)?;
        start_transaction(&mut tx)
            .await
            .map_err(rollback_db_error)?;
        self.fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        let result = transition_with_fence_where(
            &self.agents, &mut tx, agent.id.as_str(), lease.op_fence, "restarting",
            doc! {
                "owner": agent.owner.as_str(),
                "sandbox_id": agent.sandbox_id.as_str(),
                "workspace_id": agent.workspace_id.as_str(),
                "worktree_id": agent.worktree_id.as_str(),
                "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
                "$expr": {"$and": [
                    {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                    deadline,
                ]},
            },
            doc! {"$set": {"op_lease.phase": "fencing_rollback", RESTART_ROLLBACK_RESERVATION: &reservation}},
        ).await.map_err(guard_failure)?;
        if result != TransitionOutcome::Applied {
            tx.abort_guarded().await.map_err(rollback_db_error)?;
            return Ok(result);
        }
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(_) => {
                let stored = self
                    .agents
                    .find_one(doc! {
                        "_id": agent.id.as_str(),
                        "op_lease.op_fence": fence,
                        "op_lease.op_id": &lease.op_id,
                        "op_lease.phase": "fencing_rollback",
                        RESTART_ROLLBACK_RESERVATION: reservation,
                    })
                    .read_concern(mongodb::options::ReadConcern::majority())
                    .await
                    .map_err(rollback_db_error)?;
                if stored.is_some() {
                    Ok(TransitionOutcome::Applied)
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Restart rollback reservation is unconfirmed".into(),
                    ))
                }
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(rollback_db_error(error))
            }
        }
    }
}

fn rollback_db_error(error: mongodb::error::Error) -> SandboxStoreError {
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
            check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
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
        let mut tx = self
            .client
            .start_session()
            .await
            .map_err(rollback_db_error)?;
        start_transaction(&mut tx)
            .await
            .map_err(rollback_db_error)?;
        match check_fence(&self.agents, &mut tx, agent.id.as_str(), lease.op_fence)
            .await
            .map_err(guard_failure)?
        {
            FenceCheck::Current => {}
            FenceCheck::StaleFence => return Ok(TransitionOutcome::StaleFence),
            FenceCheck::Superseded => return Ok(TransitionOutcome::Superseded),
        }
        self.fence_agent_effect_transaction(&agent.id, &mut tx)
            .await
            .map_err(crate::store::agent_ownership::FenceError::into_store)?;
        let current = load_control_snapshot(self, &AgentControlTarget::from(agent), &mut tx, false)
            .await
            .map_err(rollback_lineage_error)?;
        if current.agent != *agent {
            return Ok(TransitionOutcome::Superseded);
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
        if active.operation_id != lease.op_id
            || reservation.get_str("operation_id").ok() != Some(lease.op_id.as_str())
            || reservation.get_str("action_key").ok() != Some(key.as_str())
            || reservation.get_i64("write_fence").ok() != Some(fence)
            || reservation.get_i64("authority_fence").ok() != Some(authority)
            || response.authority_fence <= lease.op_fence
            || response.receipt.live_processes != 0
            || response.receipt.slot.as_str() != agent.id.as_str()
            || response.receipt.rt_op_id != key.as_str()
            || provenance.originating_fence != original
            || provenance.workspace_id.as_deref() != Some(agent.workspace_id.as_str())
            || provenance.runtime.sandbox_id != source.stop.runtime.sandbox_id.as_str()
            || provenance.runtime.generation != source.stop.runtime.generation
            || provenance.runtime.boot_id != source.stop.runtime.boot_id
            || provenance.runtime.home_identity != source.stop.runtime.home_identity
            || !matches_retained_runtime(&current.sandbox, &source.stop.runtime)
            || current.worktree.revision != source.worktree_revision
            || agent.conversation.conversation_id.as_deref()
                != Some(source.conversation_id.as_str())
        {
            return Err(SandboxStoreError::Conflict);
        }
        fence_control_lineage(self, &current, &lease.op_id, &mut tx)
            .await
            .map_err(rollback_lineage_error)?;

        let mut stopped = agent.clone();
        stopped.status = AgentStatus::Stopped;
        stopped.stop_reason = Some(AgentStopReason::Owner);
        stopped.requested_stop_reason = None;
        stopped.stopped_at = Some(at.into());
        stopped.updated_at = at.into();
        stopped.work.settle(at.into());
        stopped.hydrate_operation_fence(response.authority_fence);
        stopped.work.cleanup_debt.clear();
        stopped.revision = stopped
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        let mut fields = agent_replacement_fields(&stopped)?;
        carry_integrity_for_revision(&current.row, agent, &stopped, &mut fields)?;
        let settled = doc! {
            "operation_id": &lease.op_id,
            "op_fence": fence,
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
        let result = transition_with_fence_where(&self.agents, &mut tx, agent.id.as_str(),
            lease.op_fence, "restarting", doc! {
                "op_lease": record_bson(lease).map_err(SandboxStoreError::Corrupt)?,
                "revision": signed(agent.revision, "Agent revision").map_err(SandboxStoreError::Corrupt)?,
                RESTART_ROLLBACK_RESERVATION: reservation.clone(),
                "$expr": {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
            },
            doc! {"$set": fields, "$unset": {
                (super::restart::ACTIVE_RESTART_FIELD): "",
                (super::restart_dispatch::DISPATCH_FIELD): "",
                (super::restart::plan::PINNED_RESTART_DISPATCH): "",
                RESTART_ROLLBACK_RESERVATION: "", (super::restart::plan::ACTIVE_RESTART_STREAM): "",
                (super::restart::plan::ACTIVE_RESTART_RELAY_PREDECESSOR): "",
            }},
        ).await.map_err(guard_failure)?;
        if result != TransitionOutcome::Applied {
            tx.abort_guarded().await.map_err(rollback_db_error)?;
            return Ok(result);
        }
        use crate::store::sandbox_events::{append_in_transaction, TransactionEventError};
        append_in_transaction(
            self,
            &mut tx,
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
            TransactionEventError::Domain(error) => error,
            TransactionEventError::Driver(error) => rollback_db_error(error),
        })?;
        match commit_transaction(&mut tx).await {
            CommitOutcome::Committed => Ok(TransitionOutcome::Applied),
            CommitOutcome::Unknown(_) => {
                let found = self.agents.find_one(doc! {
                    "_id": agent.id.as_str(), "status": "stopped",
                    "agent_settled_operation": settled, "agent_restart_rollback_finality": witness,
                }).read_concern(ReadConcern::majority()).await.map_err(rollback_db_error)?;
                if found.is_some() {
                    Ok(TransitionOutcome::Applied)
                } else {
                    Err(SandboxStoreError::Unavailable(
                        "Restart rollback settlement is unconfirmed".into(),
                    ))
                }
            }
            CommitOutcome::Retry(error) | CommitOutcome::Failed(error) => {
                Err(rollback_db_error(error))
            }
        }
    }
}

fn guard_failure(error: cma_am_mongo_primitives::guarded::GuardedWriteError) -> SandboxStoreError {
    use cma_am_mongo_primitives::guarded::GuardedWriteError;
    match error {
        GuardedWriteError::Mongo(error) => rollback_db_error(error),
        GuardedWriteError::Invalid(detail) => SandboxStoreError::Corrupt(detail),
    }
}

fn rollback_lineage_error(error: super::LineageError) -> SandboxStoreError {
    match error {
        super::LineageError::Driver(error) => rollback_db_error(error),
        super::LineageError::Domain(_) => SandboxStoreError::Conflict,
        super::LineageError::ReceiptCorrupt(detail) => SandboxStoreError::Corrupt(detail),
    }
}
