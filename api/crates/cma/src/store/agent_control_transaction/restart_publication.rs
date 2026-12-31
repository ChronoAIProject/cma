//! Atomically publish the restart and any terminal event from the original Stop.

use crate::store::agent_control_attempt::{Body, BodyError, Completion, Stage};

use super::{fence_control_lineage, load_control_snapshot, signed, ApplyError};
use crate::store::{
    agent_conversation_store::ApplyError as BudgetError,
    agent_log_integrity::{carry_integrity_for_revision, TransactionLogError},
    agent_log_segments::{
        transaction_scope::TransactionScope,
        writer_commit::{AggregateUpdate, PublicationInput},
    },
    budget::settle_owner_stop,
    sandbox_mongo::{record_bson, MongoSandboxStore},
};
pub(in crate::store) use cma_core_store::agent_restart_receipt::RecordedRestart;
pub(in crate::store) use cma_core_store::control_publication_error::PublicationError;
use cma_core_store::agent_control_transaction::publication;
use futures_util::future::BoxFuture;
use layer2_core::sandbox::{store::SandboxStoreError, Agent};
use mongodb::{
    bson::{doc, Document},
    options::ReadConcern,
    ClientSession,
};

fn settle_stop_budget<'a>(
    store: &'a MongoSandboxStore,
    current: &'a Agent,
    at: &'a str,
    session: &'a mut ClientSession,
) -> BoxFuture<'a, Result<(), TransactionLogError>> {
    Box::pin(async move {
        settle_owner_stop(store, current, at, session)
            .await
            .map_err(|error| match error {
                BudgetError::Driver(error) => TransactionLogError::Driver(error),
                BudgetError::Domain(error) => TransactionLogError::Domain(error),
            })
    })
}

pub(in crate::store) async fn record<'session>(
    store: &MongoSandboxStore,
    scope: TransactionScope<'session>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<(Option<RecordedRestart>, &'session mut ClientSession), ApplyError> {
    let source = (store, store.core());
    publication::record(source, settle_stop_budget, scope, row, input, update).await
}

pub(in crate::store) async fn record_in_scope(
    store: &MongoSandboxStore,
    scope: &mut TransactionScope<'_>,
    row: &Document,
    input: PublicationInput<'_>,
    update: AggregateUpdate,
) -> Result<Option<RecordedRestart>, PublicationError> {
    let source = (store, store.core());
    publication::record_in_scope(source, settle_stop_budget, scope, row, input, update).await
}

/// Receiver authority reserved before issuing a rollback Stop. Admission of a
/// successor control compares this witness and advances above its authority.
pub(in crate::store) use cma_core_store::agent_stop_evidence::RESTART_ROLLBACK_STOP;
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
    ) -> Result<cma_core_store::guarded::TransitionOutcome, SandboxStoreError> {
        use crate::sandbox::agent_process_proof::DurableAgentControlReceipt;
        use crate::store::{
            agent_control_lineage::matches_retained_runtime, agents::agent_replacement_fields,
        };
        use cma_core_store::guarded::{
            check_fence, lifecycle_admission_filter, FenceCheck, TransitionOutcome,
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
                        match check_fence(&store.agents, tx, agent.id.as_str(), lease.op_fence)
                            .await
                            ?
                        {
                            FenceCheck::Current => {}
                            FenceCheck::StaleFence => return Ok(Body::Unchanged(TransitionOutcome::StaleFence)),
                            FenceCheck::Superseded => return Ok(Body::Unchanged(TransitionOutcome::Superseded)),
                        }
                        store.fence_agent_effect_transaction(&agent.id, tx)
                            .await?;
                        let current = load_control_snapshot(store, &AgentControlTarget::from(agent), tx, false)
                            .await
                            .map_err(rollback_lineage_error)?;
                        if !super::same_agent_with_renewed_lease(&current.agent, agent, lease) {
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
                            || provenance.runtime.sandbox_id != source.runtime().sandbox_id.as_str()
                            || provenance.runtime.generation != source.runtime().generation
                            || provenance.runtime.boot_id != source.runtime().boot_id
                            || provenance.runtime.home_identity != source.runtime().home_identity
                            || !matches_retained_runtime(&current.sandbox, source.runtime())
                            || current.worktree.revision != source.worktree_revision
                            || agent.conversation.conversation_id.as_deref()
                                != Some(source.conversation_id.as_str())
                        {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        fence_control_lineage(store, &current, &lease.op_id, tx)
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
                        let result = store.agents.update_one(filter, doc! {"$set": fields, "$unset": {
                                (super::restart::ACTIVE_RESTART_FIELD): "",
                                (super::restart_dispatch::DISPATCH_FIELD): "",
                                (super::restart::plan::PINNED_RESTART_DISPATCH): "",
                                RESTART_ROLLBACK_RESERVATION: "", (super::restart::plan::ACTIVE_RESTART_STREAM): "",
                                (super::restart::plan::ACTIVE_RESTART_RELAY_PREDECESSOR): "",
                            }},
                        ).session(&mut *tx).await?;
                        if result.matched_count != 1 {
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
                ..
            } => {
                let found = self.agents.find_one(doc! {
                    "_id": agent.id.as_str(), "status": "stopped",
                    "op_lease.op_fence": authority,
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
