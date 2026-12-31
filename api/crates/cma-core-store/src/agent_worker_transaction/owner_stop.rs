//! Settle an acknowledged Stop of an Agent with its last log entry, its Worktree and the event of its Sandbox.
use cma_kit_mongo::{record_bson, signed};
use futures_util::future::BoxFuture;
use layer2_core::{
    agent_ownership::STORE_DEADLINE_MS,
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{
            AgentControlTarget, AgentRuntimeLineage, AgentWorkMutation,
            AgentWorkPublicationLineage, AgentWorkPublicationParents, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason, SandboxEventKind,
        WorktreeStatus,
    },
    seconds_from_rfc3339, AgentId,
};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    options::ReadConcern,
    ClientSession,
};
use serde::{de::DeserializeOwned, Serialize};
use std::{fmt::Display, time::Duration};

use super::{
    publication_parents::rules::lease_settled, publication_write::interrupts_turn,
    startup_ready::AppendEvent,
};
use crate::{
    agent_admission_errors::ApplyError,
    agent_control_attempt::{lineage_failure, Body, BodyError, Completion},
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        matches_retained_runtime,
        snapshot::{load_control_snapshot, ControlSnapshot, LineageReaders},
    },
    agent_control_transaction::{
        publication::{record_in_scope, SettleStopBudget},
        same_agent_with_renewed_lease,
    },
    agent_log_segments::{
        log_store::SegmentLogStore,
        publication::{request_digest, result_digest, PublicationIdentity},
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{
            rules::stored_exactly, AggregateUpdate, PublicationInput, PublicationStore,
        },
        writer_plan::capacity::AppendCapacity,
    },
    agent_log_storage::{append_readback::CompleteLogReader, scan_telemetry::ScanCaller},
    agent_stop_evidence::{
        matches_stop_effect, read_owner_stop_acknowledgement, OwnerStopAcknowledgement, StopParts,
        OWNER_STOP_ACKNOWLEDGEMENT,
    },
    control_publication_error::PublicationError,
    conversation_checkpoint_storage::carry_fields,
    guarded::{
        check_fence, lifecycle_admission_filter, preempt_with_fence, transition_with_fence_where,
        GuardedWriteError, TransitionOutcome,
    },
    sandbox_storage::agent_records::agent_replacement_fields,
    sandbox_transactions::stop_settlement_query::{self, StopWriteIdentity},
    worktrees::worktree_replacement_fields,
    CoreStore,
};

pub mod rules;
use rules::{
    keeps_stop_reply, stop_budget, stop_end, stop_fails_worktree, stop_fence, stop_log,
    stop_numbers, stop_overflow_field, stop_parents_kept, stop_settles, worktree_failed,
    ParentRevisions, StopBudget, StopEnd, StopLog, StopNumbers, StopReasons, StopRequest,
};

/// Hold the ownership of this Agent in the transaction. The application owns the fence.
pub type FenceEffect<S> =
    for<'a> fn(&'a S, &'a AgentId, &'a mut ClientSession) -> BoxFuture<'a, Result<(), BodyError>>;

/// What the application adds to the settlement of a Stop or of a finished Restart.
pub struct SettlementSteps<S> {
    pub readers: LineageReaders,
    pub settle_budget: SettleStopBudget<S>,
    pub append_event: AppendEvent<S>,
    pub fence_effect: FenceEffect<S>,
}

/// A Stop that the runtime acknowledged, with the parents that the worker observed.
pub struct AcknowledgedStop<'a, R> {
    pub agent: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub receipt: &'a R,
    pub parts: StopParts<R>,
    pub parents: &'a AgentWorkPublicationParents,
    pub completed_at: &'a str,
}

/// An acknowledged Stop that may be settled. Only [`AcknowledgedStop::admitted`] makes one.
pub struct AdmittedStop<'a, R> {
    stop: AcknowledgedStop<'a, R>,
    reason: &'static str,
    runtime: AgentRuntimeLineage,
}

/// The stopped Agent of one settlement with the two values that prove its write.
#[derive(Debug)]
pub struct SettledStop {
    pub operation: Document,
    pub finality: Bson,
    pub agent: Agent,
}

/// The fields of the stopped Agent, and whether the reply stays beside it.
struct StopFields {
    fields: Document,
    revision: i64,
    operation: Document,
    finality: Bson,
    keeps_reply: bool,
}

/// Close the budget of the turn that a worker publication interrupts.
// formal: core — Close the budget only for a publication that interrupts a turn, with its parents and an owner Stop on the row. | MongoDB driver, BSON and the receipt of the runtime | The receipt is read only for such a publication with parents. | agent_worker_transaction::owner_stop::rules::stop_budget
pub async fn settle_interrupted<S, R: Clone + DeserializeOwned>(
    (store, settle_budget): (&S, SettleStopBudget<S>),
    (row, current): (&Document, &Agent),
    mutation: &AgentWorkMutation,
    parents: Option<&AgentWorkPublicationParents>,
    parts: StopParts<R>,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let receipt = || {
        matches!(
            read_owner_stop_acknowledgement(row, current, parts),
            Ok(Some(_))
        )
    };
    match stop_budget(interrupts_turn(mutation), parents.is_some(), receipt) {
        StopBudget::Unchanged => Ok(()),
        StopBudget::Refused => Err(ApplyError::Domain(SandboxStoreError::Conflict)),
        StopBudget::Settle => {
            settle_budget(store, current, &mutation.appended_at, session).await?;
            Ok(())
        }
    }
}

/// Name the exact unfinished Stop that a settlement writes over.
// formal: core — Select the numbered Stop, or name the number that does not fit. | BSON and std::fmt | The filter comes from the checked guard of the write. | agent_worker_transaction::owner_stop::rules::stop_overflow_field
pub fn settlement_predicate(
    agent: &Agent,
    lease: &ActiveOpLease,
) -> Result<Document, GuardedWriteError> {
    let identity = StopWriteIdentity {
        owner: agent.owner.as_str(),
        workspace: agent.workspace_id.as_str(),
        sandbox: agent.sandbox_id.as_str(),
        worktree: agent.worktree_id.as_str(),
    };
    stop_settlement_query::settlement_predicate(identity, agent.revision, lease).map_err(
        |overflow| {
            let field = stop_overflow_field(overflow);
            GuardedWriteError::Invalid(format!("{field} exceeds the BSON integer range"))
        },
    )
}

// formal: no decision — Report a failed read with its own text.
fn unavailable(error: impl Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

impl<'a, R> AcknowledgedStop<'a, R> {
    /// Accept this Stop for its settlement, or report a conflict.
    // formal: core — Accept the reply to this executing Stop of the owner or of a retired binding. | Layer 2 Agent, stop reasons and timestamps | A receipt of another control has no reply to compare. Also decided by sandbox_transactions::stop_settlement::stop_effect_matches. | agent_worker_transaction::owner_stop::rules::stop_settles
    pub fn admitted(self) -> Result<AdmittedStop<'a, R>, SandboxStoreError> {
        let (agent, lease) = (self.agent, self.lease);
        let reason = agent
            .requested_stop_reason
            .as_ref()
            .map(AgentStopReason::as_str);
        let Some((reason, (provenance, response))) = reason.zip((self.parts)(self.receipt)) else {
            return Err(SandboxStoreError::Conflict);
        };
        let authorized = matches!(
            self.parents.lineage,
            AgentWorkPublicationLineage::Authorized
        );
        let request = StopRequest {
            reason: Some(reason),
            operation: lease.op_kind,
            phase: lease.phase,
            status: agent.status,
            active_turn: agent.conversation.active_turn,
            authorized,
        };
        let reasons = StopReasons {
            owner: AgentStopReason::Owner.as_str(),
            binding_retired: AgentStopReason::BindingRetired.as_str(),
        };
        let answered = matches_stop_effect(agent, lease, provenance, response);
        let completed_at = seconds_from_rfc3339(self.completed_at);
        if !stop_settles(request, reasons, answered, completed_at) {
            return Err(SandboxStoreError::Conflict);
        }
        let runtime = AgentRuntimeLineage {
            sandbox_id: agent.sandbox_id.clone(),
            generation: provenance.runtime.generation,
            boot_id: provenance.runtime.boot_id.clone(),
            home_identity: provenance.runtime.home_identity.clone(),
        };
        Ok(AdmittedStop {
            stop: self,
            reason,
            runtime,
        })
    }
}

impl<R: Clone + Serialize + Sync> AdmittedStop<'_, R> {
    /// The stopped Agent at its next revision, and the entry that ends its log.
    // formal: core — Give the stopped Agent the next revision and its entry the next place. | Layer 2 Agent and log entry | A full revision is a conflict, and a full log a sequence conflict. | agent_worker_transaction::owner_stop::rules::stop_numbers
    fn stopped(&self, current: &Agent) -> Result<(Agent, [AgentLogEntry; 1]), SandboxStoreError> {
        let (agent, at) = (self.stop.agent, self.stop.completed_at);
        let numbers = stop_numbers(current.revision, agent.conversation.last_seq);
        let (revision, seq) = match numbers {
            StopNumbers::Next { revision, entry } => (revision, entry),
            StopNumbers::RevisionFull => return Err(SandboxStoreError::Conflict),
            StopNumbers::LogFull => return Err(SandboxStoreError::SequenceConflict),
        };
        let mut stopped = current.clone();
        stopped.status = AgentStatus::Stopped;
        stopped.stop_reason = stopped.requested_stop_reason.take();
        stopped.stopped_at = Some(at.into());
        stopped.updated_at = at.into();
        stopped.work.settle(at.into());
        stopped.hydrate_operation_fence(self.stop.lease.op_fence);
        stopped.revision = revision;
        stopped.conversation.last_seq = seq;
        let entry = AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: at.into(),
            kind: AgentLogKind::Stopped {
                reason: self.reason.into(),
            },
        };
        Ok((stopped, [entry]))
    }

    // formal: core — Keep the reply beside a stopped Agent only when its owner can restart the conversation. | BSON and the receipt of the runtime | The Agent, its checkpoint, the ended operation and the reply are encoded in this order. | agent_worker_transaction::owner_stop::rules::keeps_stop_reply
    fn fields(&self, row: &Document, stopped: &Agent) -> Result<StopFields, SandboxStoreError> {
        let AcknowledgedStop {
            agent,
            lease,
            receipt,
            parts,
            completed_at,
            ..
        } = &self.stop;
        let mut fields = agent_replacement_fields(stopped)?;
        carry_fields(row, agent, stopped, &mut fields)?;
        let number = |value, field: &str| signed(value, field).map_err(SandboxStoreError::Corrupt);
        let revision = number(stopped.revision, "Agent revision")?;
        let operation = doc! {
            "operation_id": &lease.op_id,
            "op_fence": number(lease.op_fence, "Stop operation fence")?,
            "observation_generation": revision,
        };
        fields.insert("agent_settled_operation", &operation);
        let finality = record_bson(receipt).map_err(SandboxStoreError::Corrupt)?;
        fields.insert("agent_stop_finality", &finality);
        let conversation = agent.conversation.conversation_id.as_deref();
        let owner = AgentStopReason::Owner.as_str();
        let keeps_reply = keeps_stop_reply(conversation, self.reason, owner);
        if keeps_reply {
            let at = (*completed_at).to_owned();
            let reply = OwnerStopAcknowledgement::from_effect(agent, lease, *receipt, *parts, at)?;
            fields.extend(reply.settlement_fields()?);
        }
        Ok(StopFields {
            fields,
            revision,
            operation,
            finality,
            keeps_reply,
        })
    }

    /// Write the stopped Agent, its log entry, its Worktree and its event in the caller's transaction.
    // formal: core — Settle the Stop only while the Agent, its parents and its runtime are the ones that answered. | MongoDB driver and BSON | The fence is checked first. Each refusal ends the settlement before the next write. Also decided by agent_worker_transaction::owner_stop::rules::stop_fence, agent_worker_transaction::owner_stop::rules::stop_log and agent_worker_transaction::publication_parents::rules::lease_settled. | agent_worker_transaction::owner_stop::rules::stop_parents_kept
    pub async fn settle<S>(
        &self,
        (store, core): (&S, &CoreStore),
        steps: &SettlementSteps<S>,
        mut scope: TransactionScope<'_>,
    ) -> Result<Body<TransitionOutcome, SettledStop>, BodyError>
    where
        S: PublicationStore<Identity = TransactionIdentity>
            + CompleteLogReader<Caller = ScanCaller>,
    {
        let (agent, lease) = (self.stop.agent, self.stop.lease);
        let (id, superseded) = (agent.id.as_str(), TransitionOutcome::Superseded);
        let agents = core.agents();
        let fence = check_fence(&agents, scope.session(), id, lease.op_fence).await?;
        if let Some(refused) = stop_fence(fence) {
            return Ok(Body::Unchanged(refused));
        }
        let target = AgentControlTarget::from(agent);
        let current = load_control_snapshot(core, steps.readers, &target, scope.session(), false)
            .await
            .map_err(lineage_failure)?;
        if !self.still_answers(&current) {
            return Ok(Body::Unchanged(superseded));
        }
        let (stopped, logs) = self.stopped(&current.agent)?;
        let StopFields {
            fields,
            revision,
            operation,
            finality,
            keeps_reply,
        } = self.fields(&current.row, &stopped)?;
        let sequence = signed(agent.conversation.last_seq, "Agent log sequence")
            .map_err(SandboxStoreError::Corrupt)?;
        let mut predicate = settlement_predicate(agent, lease)?;
        predicate.insert("last_seq", sequence);
        predicate.insert("record.conversation.last_seq", sequence);
        let stopping = AgentStatus::Stopping.as_str();
        let filter = lifecycle_admission_filter(id, Some(lease.op_fence), stopping, predicate)?;
        let found = scope.find_projected(&agents, filter.clone(), doc! {"_id": 1});
        if found.await?.is_none() {
            return Ok(Body::Unchanged(superseded));
        }
        let identity = PublicationIdentity {
            key: lease
                .effect_keys(id)
                .supervisor_operation_key("publish_owner_stop")
                .to_string(),
            fingerprint: request_digest(self.stop.receipt)?,
            appended_at: self.stop.completed_at.into(),
        };
        let input = PublicationInput {
            operation: &identity,
            current: agent,
            next: &stopped,
            logs: &logs,
            capacity: AppendCapacity::StopOrFailure,
            result_digest: result_digest(&finality)?,
        };
        let recorded = record_in_scope(
            (store, core),
            steps.settle_budget,
            &mut scope,
            &current.row,
            input,
            AggregateUpdate { filter, fields },
        )
        .await;
        let tx = scope.release();
        let lost = |error: &PublicationError| matches!(error, PublicationError::LegacyConflict);
        match stop_log(recorded, lost) {
            StopLog::Written => {}
            StopLog::Missing => return Err(SandboxStoreError::SequenceConflict.into()),
            StopLog::Superseded => return Ok(Body::Unchanged(superseded)),
            StopLog::Failed(error) => return Err(error.into_log().into()),
        }
        (steps.fence_effect)(store, &agent.id, tx).await?;
        fence_lineage(core, &current, &lease.op_id, FencePurpose::Control, tx)
            .await
            .map_err(lineage_failure)?;
        if !keeps_reply {
            let written = transition_with_fence_where(
                &agents,
                tx,
                id,
                lease.op_fence,
                AgentStatus::Stopped.as_str(),
                doc! {"revision": revision, "agent_settled_operation": &operation},
                doc! {"$unset": {(OWNER_STOP_ACKNOWLEDGEMENT): ""}},
            )
            .await?;
            if !lease_settled(written) {
                return Ok(Body::Unchanged(written));
            }
        }
        let source = (store, core);
        let at = &stopped.updated_at;
        let written = finish_stop_companions(source, steps.append_event, tx, &current, at).await?;
        if !lease_settled(written) {
            return Ok(Body::Unchanged(written));
        }
        Ok(Body::Write(SettledStop {
            operation,
            finality,
            agent: stopped,
        }))
    }

    // formal: core — Compare the Agent, the three revisions and the runtime with the ones of the acknowledgement. | Layer 2 Agent and Sandbox | Also decided by agent_control_transaction::rules::renewed_agent and agent_control_lineage::rules::retained_runtime. | agent_worker_transaction::owner_stop::rules::stop_parents_kept
    fn still_answers(&self, current: &ControlSnapshot) -> bool {
        let AcknowledgedStop {
            agent,
            lease,
            parents,
            ..
        } = &self.stop;
        let now = ParentRevisions {
            sandbox: current.sandbox.revision,
            workspace: current.workspace.revision,
            worktree: current.worktree.revision,
        };
        let observed = ParentRevisions {
            sandbox: parents.sandbox_revision,
            workspace: parents.workspace_revision,
            worktree: parents.worktree_revision,
        };
        let same_agent = same_agent_with_renewed_lease(&current.agent, agent, lease);
        stop_parents_kept(same_agent, now, observed, || {
            matches_retained_runtime(&current.sandbox, &self.runtime)
        })
    }

    /// Answer the caller, and read the stopped Agent back after a commit without an answer.
    // formal: core — Report an unknown commit as applied only when the stopped Agent is stored unchanged. | MongoDB driver | The read waits for the time of the commit, and without that time nothing is read. Also decided by agent_worker_transaction::owner_stop::rules::stop_end. | agent_log_segments::writer_commit::rules::stored_exactly
    pub async fn finish(
        &self,
        (store, core): (&impl SegmentLogStore, &CoreStore),
        readers: LineageReaders,
        completion: Completion<TransitionOutcome, SettledStop>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let (settled, at): (SettledStop, Timestamp) = match stop_end(completion) {
            StopEnd::Answer(outcome) => return Ok(outcome),
            StopEnd::Unconfirmed(error) => return Err(unavailable(error)),
            StopEnd::ReadBack { write, at } => (write, at),
        };
        let agent = self.stop.agent;
        let mut session = store.client().start_session().await.map_err(unavailable)?;
        session.advance_operation_time(at);
        let row = core
            .agents()
            .find_one(doc! {
                "_id": agent.id.as_str(),
                "owner": agent.owner.as_str(),
                "sandbox_id": agent.sandbox_id.as_str(),
                "workspace_id": agent.workspace_id.as_str(),
                "worktree_id": agent.worktree_id.as_str(),
                "agent_settled_operation": settled.operation,
                "agent_stop_finality": settled.finality,
            })
            .read_concern(ReadConcern::majority())
            .max_time(Duration::from_millis(STORE_DEADLINE_MS))
            .session(&mut session)
            .await
            .map_err(unavailable)?;
        let recorded = row.as_ref().map(readers.agent).transpose()?;
        if stored_exactly(recorded.as_ref(), &settled.agent, Agent::eq) {
            return Ok(TransitionOutcome::Applied);
        }
        Err(SandboxStoreError::Unavailable(
            "Stop settlement has no exact durable acknowledgement".into(),
        ))
    }
}

/// Fail the Worktree that a Stop leaves unfinished, then report the stopped Agent to its Sandbox.
/// The caller owns the settlement transaction and its commit.
// formal: core — Fail only a Worktree that is still being created, and append the event only after that write. | MongoDB driver and BSON | Another owner of the Worktree supersedes the Stop. Also decided by agent_worker_transaction::owner_stop::rules::worktree_failed. | agent_worker_transaction::owner_stop::rules::stop_fails_worktree
pub async fn finish_stop_companions<S>(
    (store, core): (&S, &CoreStore),
    append_event: AppendEvent<S>,
    tx: &mut ClientSession,
    snapshot: &ControlSnapshot,
    at: &str,
) -> Result<TransitionOutcome, BodyError> {
    if stop_fails_worktree(snapshot.worktree.status) {
        let mut worktree = snapshot.worktree.clone();
        worktree
            .transition(WorktreeStatus::Failed)
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?;
        let change = doc! {"$set": worktree_replacement_fields(&worktree)?};
        let (rows, id) = (core.worktree_rows(), worktree.id.as_str());
        let written = preempt_with_fence(&rows, tx, id, doc! {}, change).await?;
        if !worktree_failed(written) {
            return Ok(TransitionOutcome::Superseded);
        }
    }
    let agent = &snapshot.agent;
    let event = SandboxEventKind::AgentStatusChanged {
        agent_id: agent.id.clone(),
        from: AgentStatus::Stopping,
        to: AgentStatus::Stopped,
    };
    append_event(store, (&agent.sandbox_id, at), event, tx).await?;
    Ok(TransitionOutcome::Applied)
}
