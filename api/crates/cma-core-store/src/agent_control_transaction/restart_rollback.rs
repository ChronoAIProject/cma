//! End an unfinished Restart with the Stop that it reserved, and keep the Stop before it for a Delete.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{
            AgentControlStoreError, AgentControlTarget, AgentRestartAcceptance, AgentRestartSource,
            SandboxStoreError,
        },
        Agent, AgentStatus, AgentStopReason, SandboxEventKind,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::wire::v4::{MutationProvenance, StopAgentResponse};
use mongodb::{
    bson::{deserialize_from_document, doc, Document},
    error::Error,
    options::ReadConcern,
};
use serde::Serialize;

use super::{insert_renewed_lease_filter, same_agent_with_renewed_lease, ApplyError};
use crate::{
    agent_control_attempt::{lineage_failure, Body, BodyError, Completion},
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        matches_retained_runtime,
        snapshot::{load_control_snapshot, ControlSnapshot, LineageReaders},
    },
    agent_log_segments::transaction_scope::TransactionScope,
    agent_log_storage::legacy_append::carry_integrity_for_revision,
    agent_restart_dispatch::{
        live_lease_expression, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
        PINNED_RESTART_DISPATCH,
    },
    agent_restart_predecessor::{
        qualified_restart_source, ACTIVE_RESTART_FIELD, FIELD as PREDECESSOR_FIELD,
    },
    agent_restart_work::DISPATCH_FIELD,
    agent_stop_evidence::{
        required, rules::required_value, stop_reply, StopParts, RESTART_ROLLBACK_STOP,
        ROLLBACK_STOP_FINALITY,
    },
    agent_worker_store::work_claim::rules::next_revision,
    agent_worker_transaction::{
        owner_stop::{rules::stop_fence, FenceEffect},
        startup_ready::AppendEvent,
    },
    guarded::{check_fence, lifecycle_admission_filter, TransitionOutcome},
    sandbox_storage::agent_records::agent_replacement_fields,
    worktrees::rules::cas_matched_one,
    CoreStore,
};

pub mod reservation;
pub mod rules;
use rules::{
    closed_stop_time, keeps_closed_stop, rollback_end, rollback_reply, rollback_stopped,
    RestartedFrom, RollbackEnd, RolledBack, StoredReservation,
};

/// The Stop of a rollback under which its Restart waits, as the row keeps it. A later control
/// compares this value and takes a fence above its authority.
pub const RESTART_ROLLBACK_RESERVATION: &str = "restart_rollback_reservation";

/// What the application adds to the settlement of a rolled back Restart.
pub struct RollbackSteps<S> {
    pub readers: LineageReaders,
    pub append_event: AppendEvent<S>,
    pub fence_effect: FenceEffect<S>,
}

/// A Restart whose rollback Stop the runtime acknowledged.
pub struct StoppedRestart<'a, R> {
    pub agent: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub receipt: &'a R,
    pub parts: StopParts<R>,
    pub completed_at: &'a str,
}

/// A rolled back Restart that may be settled. Only [`StoppedRestart::admitted`] makes one.
pub struct AdmittedRollback<'a, R> {
    restart: StoppedRestart<'a, R>,
    reply: (&'a MutationProvenance, &'a StopAgentResponse),
}

/// The three values that prove the write of one settlement.
#[derive(Debug)]
pub struct SettledRollback {
    pub authority: i64,
    pub operation: Document,
    pub finality: Document,
}

/// The reservation of the row, the conversation that the Restart came from and the fence of the reply.
struct ConfirmedRollback {
    reservation: Document,
    conversation: String,
    authority: i64,
}

// formal: no decision — Report a driver error as unavailable with its own text.
pub(super) fn unavailable(error: Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Store one number as BSON keeps it. | BSON integer conversion | A number beyond the signed range is corruption that names the field. | restart_rollback::a_number_beyond_the_signed_range_is_named
pub(super) fn number(value: u64, field: &str) -> Result<i64, SandboxStoreError> {
    signed(value, field).map_err(SandboxStoreError::Corrupt)
}

/// Borrow the source of a Restart for the rules.
#[doc(hidden)]
// formal: blocked — Borrow the source of a Restart for the rules. | Layer 2 Restart source | Each text is borrowed and both numbers are copied unchanged. | restart_rollback::the_source_of_a_restart_keeps_every_value
pub fn restarted_from<'a>(operation: &'a str, source: &'a AgentRestartSource) -> RestartedFrom<'a> {
    let runtime = source.runtime();
    RestartedFrom {
        operation,
        sandbox: runtime.sandbox_id.as_str(),
        generation: runtime.generation,
        boot: &runtime.boot_id,
        home: &runtime.home_identity,
        worktree_revision: source.worktree_revision,
        conversation: &source.conversation_id,
    }
}

impl<'a, R> StoppedRestart<'a, R> {
    /// Accept this Stop for the settlement of its Restart, or report a conflict.
    // formal: core — Accept the reply to the Stop of a reserved rollback. | Runtime receipt and timestamp decoder | A receipt of another control has no reply. | agent_control_transaction::restart_rollback::rules::rollback_reply
    pub fn admitted(self) -> Result<AdmittedRollback<'a, R>, SandboxStoreError> {
        let completed_at = seconds_from_rfc3339(self.completed_at);
        let reply = (self.parts)(self.receipt);
        let reply = rollback_reply(self.lease.op_kind, self.lease.phase, completed_at, reply);
        let reply = reply.ok_or(SandboxStoreError::Conflict)?;
        Ok(AdmittedRollback {
            restart: self,
            reply,
        })
    }
}

impl<R: Serialize + Sync> AdmittedRollback<'_, R> {
    /// Stop the Agent, end its Restart and append the event in the caller's transaction.
    // formal: core — Settle the rollback only while the Agent, its lease, its reservation and its runtime are the ones that answered. | MongoDB driver and BSON | The fence is checked first. Each refusal ends the settlement before the next write. Also decided by agent_control_transaction::rules::renewed_agent and worktrees::rules::cas_matched_one. | agent_worker_transaction::owner_stop::rules::stop_fence
    pub async fn settle<S>(
        &self,
        (store, core): (&S, &CoreStore),
        steps: &RollbackSteps<S>,
        scope: TransactionScope<'_>,
    ) -> Result<Body<TransitionOutcome, SettledRollback>, BodyError> {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
        let (id, superseded) = (agent.id.as_str(), TransitionOutcome::Superseded);
        let (agents, tx) = (core.agents(), scope.release());
        let fence = check_fence(&agents, tx, id, lease.op_fence).await?;
        if let Some(refused) = stop_fence(fence) {
            return Ok(Body::Unchanged(refused));
        }
        (steps.fence_effect)(store, &agent.id, tx).await?;
        let target = AgentControlTarget::from(agent);
        let current = load_control_snapshot(core, steps.readers, &target, tx, false)
            .await
            .map_err(lineage_failure)?;
        if !same_agent_with_renewed_lease(&current.agent, agent, lease) {
            return Ok(Body::Unchanged(superseded));
        }
        let confirmed = self.confirmed(&current)?;
        fence_lineage(core, &current, &lease.op_id, FencePurpose::Control, tx)
            .await
            .map_err(lineage_failure)?;
        let stopped = self.stopped()?;
        let (fields, settled) = self.fields(&current.row, &stopped, &confirmed)?;
        let filter = self.filter(&confirmed)?;
        let ended = doc! {
            (ACTIVE_RESTART_FIELD): "",
            (DISPATCH_FIELD): "",
            (PINNED_RESTART_DISPATCH): "",
            (RESTART_ROLLBACK_RESERVATION): "",
            (ACTIVE_RESTART_STREAM): "",
            (ACTIVE_RESTART_RELAY_PREDECESSOR): "",
        };
        let written = agents
            .update_one(filter, doc! {"$set": fields, "$unset": ended})
            .session(&mut *tx)
            .await?;
        if !cas_matched_one(written.matched_count) {
            return Ok(Body::Unchanged(superseded));
        }
        let event = SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Restarting,
            to: AgentStatus::Stopped,
        };
        let at = (&agent.sandbox_id, self.restart.completed_at);
        (steps.append_event)(store, at, event, tx).await?;
        Ok(Body::Write(settled))
    }

    /// Compare the reply with the reservation of the row and with the source of the Restart.
    // formal: core — Accept only the Stop that this Restart reserved, on the runtime that it came from. | BSON and Serde decoder, Layer 2 effect key and Sandbox | The reservation is read first, then the accepted Restart; a missing one is a conflict and an unreadable one corruption. Also decided by agent_stop_evidence::rules::required_value and restart_ready_custody::retained_runtime_binding_matches. | agent_control_transaction::restart_rollback::rules::rollback_stopped
    fn confirmed(&self, current: &ControlSnapshot) -> Result<ConfirmedRollback, SandboxStoreError> {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
        let conflict = || SandboxStoreError::Conflict;
        let reservation = current.row.get_document(RESTART_ROLLBACK_RESERVATION);
        let reservation = reservation.map_err(|_| conflict())?;
        let active: AgentRestartAcceptance = required(&current.row, ACTIVE_RESTART_FIELD)?;
        let source = required_value(active.source, conflict())?;
        let effect = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key(RESTART_ROLLBACK_STOP);
        let reply = stop_reply(self.reply);
        let stored_fence = number(lease.op_fence, "Restart fence")?;
        let authority = number(reply.effect.authority_fence, "Restart receiver authority")?;
        let rollback = RolledBack {
            operation: &lease.op_id,
            effect: effect.as_str(),
            agent: agent.id.as_str(),
            workspace: agent.workspace_id.as_str(),
            conversation: agent.conversation.conversation_id.as_deref(),
            origin: lease.originating_fence(),
            fence: lease.op_fence,
            stored_fence,
            stored_authority: authority,
        };
        let reserved = StoredReservation {
            operation: reservation.get_str("operation_id").ok(),
            effect: reservation.get_str("action_key").ok(),
            fence: reservation.get_i64("write_fence").ok(),
            authority: reservation.get_i64("authority_fence").ok(),
        };
        let runtime = source.runtime();
        let from = restarted_from(&active.operation_id, &source);
        let retained = || matches_retained_runtime(&current.sandbox, runtime);
        let worktree = current.worktree.revision;
        if !rollback_stopped(&rollback, &reserved, &from, &reply, worktree, retained) {
            return Err(conflict());
        }
        Ok(ConfirmedRollback {
            reservation: reservation.clone(),
            conversation: source.conversation_id,
            authority,
        })
    }

    /// The stopped Agent at its next revision, without debts and under the fence of the reply.
    // formal: core — Give the stopped Agent the next revision. | Layer 2 Agent | A full revision is a conflict. | agent_worker_store::work_claim::rules::next_revision
    fn stopped(&self) -> Result<Agent, SandboxStoreError> {
        let (mut stopped, at) = (self.restart.agent.clone(), self.restart.completed_at);
        let (_, response) = self.reply;
        stopped.status = AgentStatus::Stopped;
        stopped.stop_reason = Some(AgentStopReason::Owner);
        stopped.requested_stop_reason = None;
        stopped.stopped_at = Some(at.into());
        stopped.updated_at = at.into();
        stopped.work.settle(at.into());
        stopped.hydrate_operation_fence(response.authority_fence);
        stopped.work.cleanup_debt.clear();
        let revision = next_revision(stopped.revision);
        stopped.revision = revision.ok_or(SandboxStoreError::Conflict)?;
        Ok(stopped)
    }

    // formal: blocked — Encode the stopped Agent, the ended Restart and the proof of its Stop. | BSON and the receipt of the runtime | The Agent is encoded first, then the proof of its log, the ended operation, the reply and the two fences. | restart_rollback::a_rollback_stops_its_agent_and_ends_its_restart_together
    fn fields(
        &self,
        row: &Document,
        stopped: &Agent,
        confirmed: &ConfirmedRollback,
    ) -> Result<(Document, SettledRollback), SandboxStoreError> {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
        let authority = confirmed.authority;
        let mut fields = agent_replacement_fields(stopped)?;
        carry_integrity_for_revision(row, agent, stopped, &mut fields)?;
        let operation = doc! {
            "operation_id": &lease.op_id,
            "op_fence": authority,
            "observation_generation": number(stopped.revision, "Agent revision")?,
        };
        let finality = doc! {
            "reservation": &confirmed.reservation,
            "receipt": record_bson(self.restart.receipt).map_err(SandboxStoreError::Corrupt)?,
            "conversation_id": &confirmed.conversation,
            "completed_at": self.restart.completed_at,
        };
        let origin = number(lease.originating_fence(), "original Restart fence")?;
        fields.insert("agent_settled_operation", &operation);
        fields.insert(ROLLBACK_STOP_FINALITY, &finality);
        fields.insert("op_lease.op_fence", authority);
        fields.insert("op_lease.admitted_fence", origin);
        let settled = SettledRollback {
            authority,
            operation,
            finality,
        };
        Ok((fields, settled))
    }

    // formal: blocked — Name the restarting Agent under its live lease and this reservation. | BSON and MongoDB filter | The lease is compared by the shared filter of a renewed lease. | restart_rollback::a_rollback_stops_its_agent_and_ends_its_restart_together
    fn filter(&self, confirmed: &ConfirmedRollback) -> Result<Document, BodyError> {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
        let mut predicate = doc! {
            "revision": number(agent.revision, "Agent revision")?,
            (RESTART_ROLLBACK_RESERVATION): &confirmed.reservation,
        };
        let lease_min = insert_renewed_lease_filter(&mut predicate, lease)?;
        predicate.insert("$expr", doc! {"$and": [live_lease_expression(), lease_min]});
        let restarting = AgentStatus::Restarting.as_str();
        let (id, fence) = (agent.id.as_str(), Some(lease.op_fence));
        Ok(lifecycle_admission_filter(
            id, fence, restarting, predicate,
        )?)
    }

    /// Answer the caller, and look for the three proofs of the write after a commit without an answer.
    // formal: core — Report an unknown commit as applied only when the stopped Agent keeps every proof of it. | MongoDB driver | One majority read selects the stored proofs. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_rollback::rules::rollback_end
    pub async fn finish(
        &self,
        core: &CoreStore,
        completion: Completion<TransitionOutcome, SettledRollback>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let settled = match rollback_end(completion) {
            RollbackEnd::Answer(outcome) => return Ok(outcome),
            RollbackEnd::ReadBack(settled) => settled,
        };
        let stored = core
            .agents()
            .find_one(doc! {
                "_id": self.restart.agent.id.as_str(),
                "status": AgentStatus::Stopped.as_str(),
                "op_lease.op_fence": settled.authority,
                "agent_settled_operation": settled.operation,
                (ROLLBACK_STOP_FINALITY): settled.finality,
            })
            .read_concern(ReadConcern::majority())
            .await
            .map_err(unavailable)?;
        let unconfirmed = "Restart rollback settlement is unconfirmed".into();
        required_value(stored, SandboxStoreError::Unavailable(unconfirmed))?;
        Ok(TransitionOutcome::Applied)
    }
}

/// Keep the verified Stop before an unfinished Restart on the Agent that a Delete takes over.
// formal: core — Give the deleting Agent the end of the Stop that its Restart came from. | Layer 2 Agent and control error | Another change of the status leaves the Agent alone; a Restart without that proof is a conflict. | agent_control_transaction::restart_rollback::rules::keeps_closed_stop
pub fn preserve_closed_stop(
    current: &ControlSnapshot,
    previous: Option<&ActiveOpLease>,
    next: &mut Agent,
) -> Result<(), ApplyError> {
    if !keeps_closed_stop(current.agent.status, next.status) {
        return Ok(());
    }
    let closed = previous.and_then(|lease| closed_stop(&current.row, &current.agent, lease));
    let conflict = ApplyError::Domain(AgentControlStoreError::Conflict);
    next.stopped_at = Some(required_value(closed, conflict)?);
    next.stop_reason = Some(AgentStopReason::Owner);
    Ok(())
}

// formal: core — Read the end of the Stop that this running Restart consumed. | BSON and Serde decoder | A missing or unreadable part of the proof is no proof. Also decided by agent_restart_predecessor::rules::restart_source. | agent_control_transaction::restart_rollback::rules::closed_stop_time
fn closed_stop(row: &Document, agent: &Agent, lease: &ActiveOpLease) -> Option<String> {
    let active = row.get_document(ACTIVE_RESTART_FIELD).ok()?.clone();
    let accepted: AgentRestartAcceptance = deserialize_from_document(active).ok()?;
    let source = qualified_restart_source(row, agent, lease, &accepted)?;
    let stored = row.get_document(PREDECESSOR_FIELD).ok()?;
    let stored = stored.get_str("stopped_at").ok()?;
    closed_stop_time(stored, &source.stop.completed_at).map(str::to_owned)
}
