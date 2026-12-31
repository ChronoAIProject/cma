//! Publish the Agent that a Restart opened again, with its log, its connection and the event of its Sandbox.
use cma_kit_mongo::{record_bson, signed};
use layer2_core::{
    sandbox::{
        lifecycle::ActiveOpLease,
        store::{AgentControlTarget, AgentRestartAcceptance, SandboxStoreError},
        Agent, AgentLogEntry, AgentLogKind, AgentStatus, AgentStopReason, Sandbox,
        SandboxEventKind,
    },
    seconds_from_rfc3339,
};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentResponse};
use mongodb::{
    bson::{doc, Bson, Document, Timestamp},
    options::ReadConcern,
};
use serde::Serialize;
use std::fmt::Display;

use super::rules::{
    ready_entries, restart_answered, restart_continues, restart_idle, restart_publishable,
    ReopenParents, ReopenReply, ReopenedAgent,
};
use crate::{
    agent_control_attempt::{lineage_failure, Body, BodyError, Completion},
    agent_control_errors::history_error,
    agent_control_lineage::{
        fence::{fence_lineage, FencePurpose},
        matches_retained_runtime,
        snapshot::{load_control_snapshot, ControlSnapshot},
    },
    agent_control_transaction::{
        insert_renewed_lease_filter, publication::record, restart_rollback::restarted_from,
        same_agent_with_renewed_lease,
    },
    agent_log_segments::{
        log_store::SegmentLogStore,
        publication::{request_digest, result_digest, PublicationIdentity},
        transaction_scope::{TransactionIdentity, TransactionScope},
        writer_commit::{AggregateUpdate, PublicationInput, PublicationStore},
        writer_plan::capacity::AppendCapacity,
    },
    agent_log_storage::{append_readback::CompleteLogReader, scan_telemetry::ScanCaller},
    agent_restart_dispatch::{
        live_restart_expression, origin, PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR,
        ACTIVE_RESTART_STREAM, PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
    },
    agent_restart_predecessor::{qualified_restart_source, ACTIVE_RESTART_FIELD},
    agent_restart_receipt::{RecordedRestart, CONNECTION_FIELD},
    agent_restart_work::DISPATCH_FIELD,
    agent_stop_evidence::{decoded, required, rules::required_value},
    agent_worker_transaction::{
        owner_stop::{
            rules::{stop_end, stop_fence, StopEnd},
            SettlementSteps,
        },
        publication_parents::rules::lease_settled,
    },
    conversation_checkpoint_storage::carry_fields,
    guarded::{
        check_fence, lifecycle_admission_filter, transition_with_fence_where, TransitionOutcome,
    },
    sandbox_storage::agent_records::agent_replacement_fields,
    CoreStore,
};

/// Read the authority and the reply of a Restart from the receipt of the runtime.
pub type RestartParts<R> =
    for<'a> fn(&'a R) -> Option<(&'a MutationProvenance, &'a RestartAgentResponse)>;

/// A Restart that the runtime answered.
pub struct ReopenedRestart<'a, R> {
    pub agent: &'a Agent,
    pub lease: &'a ActiveOpLease,
    pub dispatch: &'a PinnedRestartDispatch,
    pub receipt: &'a R,
    pub parts: RestartParts<R>,
    pub published_at: &'a str,
}

/// An answered Restart that may be published. Only [`ReopenedRestart::admitted`] makes one.
pub struct AdmittedReopen<'a, R> {
    restart: ReopenedRestart<'a, R>,
    provenance: &'a MutationProvenance,
    response: &'a RestartAgentResponse,
}

/// The values that prove one publication, and its log.
pub struct PublishedRestart {
    pub proof: ReopenProof,
    pub history: RecordedRestart,
}

/// The four fields that only this publication gives to its Agent.
#[derive(Clone, Debug, PartialEq)]
pub struct ReopenProof {
    pub operation: Document,
    pub finality: Bson,
    pub attachment: Document,
    pub dispatch: Bson,
}

/// The running Restart of the row, with the two stored values that its publication must still find.
struct RunningRestart {
    active: Bson,
    pinned: Bson,
    incarnation: u64,
}

// formal: no decision — Report a failed read with its own text.
fn unavailable(error: impl Display) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}

// formal: blocked — Store one number as BSON keeps it. | BSON integer conversion | A number beyond the signed range is corruption that names the field. | restart_ready::a_number_beyond_the_signed_range_is_named
fn number(value: u64, field: &str) -> Result<i64, SandboxStoreError> {
    signed(value, field).map_err(SandboxStoreError::Corrupt)
}

// formal: blocked — Borrow the Agent that a Restart must open. | Layer 2 Agent and stop reason | Each text is borrowed, and an absent value stays absent. | restart_ready::a_restart_is_published_only_for_the_agent_that_it_left
fn reopened_agent(agent: &Agent) -> ReopenedAgent<'_> {
    let stop = agent.requested_stop_reason.as_ref();
    ReopenedAgent {
        id: agent.id.as_str(),
        workspace: agent.workspace_id.as_str(),
        conversation: agent.conversation.conversation_id.as_deref(),
        stop: stop.map(AgentStopReason::as_str),
        active_turn: agent.conversation.active_turn,
    }
}

impl<'a, R> ReopenedRestart<'a, R> {
    /// Accept this reply for the publication of its Restart, or report a conflict.
    // formal: core — Accept only the reply to the pinned effect of this running Restart. | Layer 2 effect key and Runtime Wire digest | A receipt of another control has no reply. The digest of the attachment is computed last. Also decided by agent_stop_evidence::rules::required_value. | agent_worker_transaction::restart_ready::rules::restart_answered
    pub fn admitted(self) -> Result<AdmittedReopen<'a, R>, SandboxStoreError> {
        let conflict = || SandboxStoreError::Conflict;
        let (provenance, response) = required_value((self.parts)(self.receipt), conflict())?;
        let key = self
            .lease
            .effect_keys(self.agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let admitted = AdmittedReopen {
            restart: self,
            provenance,
            response,
        };
        let ReopenedRestart {
            agent,
            lease,
            dispatch,
            ..
        } = &admitted.restart;
        let agent = reopened_agent(agent);
        let (effect, reply) = (dispatch.effect(), admitted.reply());
        let sealed = || dispatch.attachment.has_valid_sha256();
        let lease = lease.observe();
        if !restart_answered(&lease, &agent, key.as_str(), &effect, &reply, sealed) {
            return Err(conflict());
        }
        Ok(admitted)
    }
}

impl<R> AdmittedReopen<'_, R> {
    // formal: blocked — Borrow what the runtime answered. | Runtime Wire reply | Each text is borrowed and each number is copied unchanged. | restart_ready::only_the_reply_to_the_pinned_restart_is_admitted
    fn reply(&self) -> ReopenReply<'_> {
        let receipt = &self.response.receipt;
        ReopenReply {
            authority: self.response.authority_fence,
            key: &receipt.rt_op_id,
            slot: receipt.reopened.agent_id.as_str(),
            conversation: receipt.reopened.conversation_id.0.as_ref(),
            origin: origin(self.provenance),
        }
    }
}

impl<R: Serialize + Sync> AdmittedReopen<'_, R> {
    /// Write the ready Agent, its log, its parents and its event in the caller's transaction.
    // formal: core — Publish the Restart only while its row, its lease and its parents are the ones that it left. | MongoDB driver and BSON | The fence is checked first. Each refusal ends the publication before the next write. Also decided by agent_stop_evidence::rules::required_value and agent_worker_transaction::publication_parents::rules::lease_settled. | agent_worker_transaction::owner_stop::rules::stop_fence
    pub async fn settle<S>(
        &self,
        (store, core): (&S, &CoreStore),
        steps: &SettlementSteps<S>,
        mut scope: TransactionScope<'_>,
    ) -> Result<Body<TransitionOutcome, PublishedRestart>, BodyError>
    where
        S: PublicationStore<Identity = TransactionIdentity>
            + CompleteLogReader<Caller = ScanCaller>,
    {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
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
        let Some(running) = self.running(&current)? else {
            return Ok(Body::Unchanged(superseded));
        };
        let (ready, logs) = self.ready(&current.agent, running.incarnation)?;
        let (fields, proof) = self.fields(&current, &ready, &running)?;
        let filter = self.filter(&running)?;
        let found = scope.find_projected(&agents, filter.clone(), doc! {"_id": 1});
        if found.await?.is_none() {
            return Ok(Body::Unchanged(superseded));
        }
        let identity = PublicationIdentity {
            key: lease
                .effect_keys(id)
                .supervisor_operation_key("publish_restart_ready")
                .to_string(),
            fingerprint: request_digest(&running.pinned)?,
            appended_at: self.restart.published_at.into(),
        };
        let input = PublicationInput {
            operation: &identity,
            current: agent,
            next: &ready,
            logs: &logs,
            capacity: AppendCapacity::Normal,
            result_digest: result_digest(&proof.finality)?,
        };
        let update = AggregateUpdate { filter, fields };
        let source = (store, core);
        let recorded = record(
            source,
            steps.settle_budget,
            scope,
            &current.row,
            input,
            update,
        );
        let (history, tx) = recorded.await?;
        let history = required_value(history, SandboxStoreError::SequenceConflict)?;
        (steps.fence_effect)(store, &agent.id, tx).await?;
        fence_lineage(core, &current, &lease.op_id, FencePurpose::Restart, tx)
            .await
            .map_err(lineage_failure)?;
        let written = transition_with_fence_where(
            &agents,
            tx,
            id,
            lease.op_fence,
            AgentStatus::Ready.as_str(),
            doc! {
                "revision": number(ready.revision, "published revision")?,
                "agent_settled_operation": &proof.operation,
                (PINNED_RESTART_DISPATCH): &proof.dispatch,
            },
            doc! {"$unset": {
                (ACTIVE_RESTART_FIELD): "",
                (DISPATCH_FIELD): "",
                (PINNED_RESTART_DISPATCH): "",
                (ACTIVE_RESTART_STREAM): "",
                (ACTIVE_RESTART_RELAY_PREDECESSOR): "",
            }},
        )
        .await?;
        if !lease_settled(written) {
            return Ok(Body::Unchanged(written));
        }
        let event = SandboxEventKind::AgentStatusChanged {
            agent_id: agent.id.clone(),
            from: AgentStatus::Restarting,
            to: AgentStatus::Ready,
        };
        let at = (&agent.sandbox_id, self.restart.published_at);
        (steps.append_event)(store, at, event, tx).await?;
        Ok(Body::Write(PublishedRestart { proof, history }))
    }

    /// Name the Restart of this row, or nothing when another state superseded it.
    // formal: core — Name the running Restart only for the Agent that it left, under ready parents, on the runtime and with the conversation that it came from. | BSON and Serde decoder, Layer 2 Agent and Sandbox | A missing record is a conflict and an unreadable one corruption. The lease and the time are compared last, and a refused one is a conflict. Also decided by agent_worker_transaction::restart_ready::rules::restart_idle, agent_worker_transaction::restart_ready::rules::restart_publishable, agent_restart_predecessor::rules::restart_source and agent_stop_evidence::rules::required_value. | agent_worker_transaction::restart_ready::rules::restart_continues
    fn running(
        &self,
        current: &ControlSnapshot,
    ) -> Result<Option<RunningRestart>, SandboxStoreError> {
        let ReopenedRestart {
            agent,
            lease,
            dispatch,
            published_at,
            ..
        } = &self.restart;
        let conflict = || SandboxStoreError::Conflict;
        let row = &current.row;
        let active = required_value(row.get(ACTIVE_RESTART_FIELD), conflict())?;
        let pinned = record_bson(dispatch).map_err(SandboxStoreError::Corrupt)?;
        let accepted: AgentRestartAcceptance = decoded(active)?;
        let Some(source) = qualified_restart_source(row, &current.agent, lease, &accepted) else {
            return Ok(None);
        };
        let parents = ReopenParents {
            sandbox: current.sandbox.status,
            workspace: current.workspace.status,
            worktree: current.worktree.status,
            worktree_revision: current.worktree.revision,
        };
        let same = same_agent_with_renewed_lease(&current.agent, agent, lease);
        let live = reopened_agent(&current.agent);
        if !restart_idle(same, &live, &parents, source.worktree_revision) {
            return Ok(None);
        }
        let from = restarted_from(&accepted.operation_id, source);
        let (reply, effect) = (self.reply(), dispatch.effect());
        let retained = || matches_retained_runtime(&current.sandbox, source.runtime());
        let kept = || row.get(PINNED_RESTART_DISPATCH) == Some(&pinned);
        if !restart_continues(&live, &from, &reply, &effect, retained, kept) {
            return Ok(None);
        }
        let stored: ActiveOpLease = required(row, "op_lease")?;
        let (held, fence) = (current.agent.operation_fence(), lease.op_fence);
        let updated = seconds_from_rfc3339(&current.agent.updated_at);
        let published = seconds_from_rfc3339(published_at);
        if !restart_publishable(stored.renews(lease), held, fence, updated, published) {
            return Err(conflict());
        }
        Ok(Some(RunningRestart {
            active: active.clone(),
            pinned,
            incarnation: accepted.next_incarnation,
        }))
    }

    /// The ready Agent of the next incarnation, and the two entries that end its Restart.
    // formal: core — Give the opened conversation and the ready Agent the next two places of the log. | Layer 2 Agent and log entry | An Agent that cannot become ready is a conflict, and a full log a sequence conflict. Also decided by agent_stop_evidence::rules::required_value. | agent_worker_transaction::restart_ready::rules::ready_entries
    fn ready(
        &self,
        current: &Agent,
        incarnation: u64,
    ) -> Result<(Agent, [AgentLogEntry; 2]), SandboxStoreError> {
        let (agent, at) = (self.restart.agent, self.restart.published_at);
        let mut ready = current.clone();
        ready
            .transition(AgentStatus::Ready, at.into(), None)
            .map_err(|_| SandboxStoreError::Conflict)?;
        ready.ready_at = Some(at.into());
        ready.hydrate_operation_fence(self.restart.lease.op_fence);
        ready.work.cleanup_debt.clear();
        ready.work.settle(at.into());
        ready.conversation.runtime_generation = Some(incarnation);
        let entries = ready_entries(agent.conversation.last_seq);
        let (opened, last) = required_value(entries, SandboxStoreError::SequenceConflict)?;
        ready.conversation.last_seq = last;
        let entry = |seq, kind| AgentLogEntry {
            agent_id: agent.id.clone(),
            seq,
            appended_at: at.into(),
            kind,
        };
        let conversation = AgentLogKind::ConversationOpened {
            conversation_id: self.reply().conversation.to_owned(),
            runtime_generation: incarnation,
        };
        let status = AgentLogKind::StatusChanged {
            from: AgentStatus::Restarting,
            to: AgentStatus::Ready,
        };
        Ok((ready, [entry(opened, conversation), entry(last, status)]))
    }

    // formal: blocked — Encode the ready Agent, its connection and the proof of its Restart. | BSON and the receipt of the runtime | The Agent is encoded first, then its checkpoint, the attachment, the reply, the dispatch and the ended operation. | restart_ready::a_reopened_agent_is_published_with_its_log_its_connection_and_its_event
    fn fields(
        &self,
        current: &ControlSnapshot,
        ready: &Agent,
        running: &RunningRestart,
    ) -> Result<(Document, ReopenProof), SandboxStoreError> {
        let ReopenedRestart {
            agent,
            lease,
            dispatch,
            receipt,
            ..
        } = &self.restart;
        let operation = doc! {
            "operation_id": &lease.op_id,
            "op_fence": number(lease.op_fence, "Restart fence")?,
            "observation_generation": number(ready.revision, "published revision")?,
        };
        let mut fields = agent_replacement_fields(ready)?;
        carry_fields(&current.row, agent, ready, &mut fields)?;
        let connection = record_bson(&dispatch.attachment).map_err(SandboxStoreError::Corrupt)?;
        let attachment = self.attachment(&current.sandbox, running.incarnation)?;
        let finality = record_bson(receipt).map_err(SandboxStoreError::Corrupt)?;
        fields.insert(CONNECTION_FIELD, connection);
        fields.insert("runtime_attachment", &attachment);
        fields.insert("agent_restart_finality", &finality);
        fields.insert(SETTLED_RESTART_DISPATCH, &running.pinned);
        fields.insert("agent_settled_operation", &operation);
        let proof = ReopenProof {
            operation,
            finality,
            attachment,
            dispatch: running.pinned.clone(),
        };
        Ok((fields, proof))
    }

    /// The runtime that this Agent is attached to from now on.
    // formal: core — Attach the ready Agent only to the runtime that its Sandbox names. | BSON | A Sandbox without a runtime is a conflict. The reply names every other value. | agent_stop_evidence::rules::required_value
    fn attachment(
        &self,
        sandbox: &Sandbox,
        incarnation: u64,
    ) -> Result<Document, SandboxStoreError> {
        let binding = required_value(sandbox.runtime.as_ref(), SandboxStoreError::Conflict)?;
        let runtime = &self.provenance.runtime;
        let (reply, stream) = (self.reply(), self.restart.dispatch.stream_id);
        Ok(doc! {
            "version": 1_i64,
            "runtime_id": &binding.runtime_id,
            "provision_generation": number(runtime.generation, "provision generation")?,
            "boot_id": &runtime.boot_id,
            "rt_op_id": reply.key,
            "authority_fence": number(self.restart.lease.op_fence, "Restart fence")?,
            "conversation_id": reply.conversation,
            "conversation_generation": number(incarnation, "conversation generation")?,
            "stream_id": stream.map(|id| id.to_string()),
        })
    }

    // formal: blocked — Name the restarting Agent under its live lease, with its accepted Restart and its pinned dispatch. | BSON and MongoDB filter | The lease is compared by the shared filter of a renewed lease. | restart_ready::a_reopened_agent_is_published_with_its_log_its_connection_and_its_event
    fn filter(&self, running: &RunningRestart) -> Result<Document, BodyError> {
        let (agent, lease) = (self.restart.agent, self.restart.lease);
        let sequence = number(agent.conversation.last_seq, "Agent log sequence")?;
        let mut predicate = doc! {
            "revision": number(agent.revision, "Agent revision")?,
            "last_seq": sequence,
            "record.conversation.last_seq": sequence,
            (ACTIVE_RESTART_FIELD): &running.active,
            (PINNED_RESTART_DISPATCH): &running.pinned,
        };
        let lease_min = insert_renewed_lease_filter(&mut predicate, lease)?;
        let live = doc! {"$and": [live_restart_expression(), lease_min]};
        predicate.insert("$expr", live);
        let restarting = AgentStatus::Restarting.as_str();
        let (id, fence) = (agent.id.as_str(), Some(lease.op_fence));
        Ok(lifecycle_admission_filter(
            id, fence, restarting, predicate,
        )?)
    }

    /// Answer the caller, and look for the ready Agent and its log after a commit without an answer.
    // formal: core — Report an unknown commit as applied only when the ready Agent keeps every proof of it. | MongoDB driver | One snapshot at the time of the commit holds the Agent and its log, and without that time nothing is read. The log names its own rule. Also decided by agent_stop_evidence::rules::required_value. | agent_worker_transaction::owner_stop::rules::stop_end
    pub async fn finish(
        &self,
        (store, core): (&impl SegmentLogStore, &CoreStore),
        completion: Completion<TransitionOutcome, PublishedRestart>,
    ) -> Result<TransitionOutcome, SandboxStoreError> {
        let (written, at): (PublishedRestart, Timestamp) = match stop_end(completion) {
            StopEnd::Answer(outcome) => return Ok(outcome),
            StopEnd::Unconfirmed(error) => return Err(unavailable(error)),
            StopEnd::ReadBack { write, at } => (write, at),
        };
        let PublishedRestart { proof, history } = written;
        let mut session = store
            .client()
            .start_session()
            .snapshot(true)
            .snapshot_time(at)
            .await
            .map_err(unavailable)?;
        let stored = core
            .agents()
            .find_one(doc! {
                "_id": self.restart.agent.id.as_str(),
                "status": AgentStatus::Ready.as_str(),
                "agent_settled_operation": proof.operation,
                "agent_restart_finality": proof.finality,
                "runtime_attachment": proof.attachment,
                (SETTLED_RESTART_DISPATCH): proof.dispatch,
            })
            .session(&mut session)
            .read_concern(ReadConcern::snapshot())
            .await
            .map_err(unavailable)?;
        let unconfirmed = "Restart Ready publication is unconfirmed".into();
        required_value(stored, SandboxStoreError::Unavailable(unconfirmed))?;
        history
            .verify(store, &mut session)
            .await
            .map_err(history_error)?;
        Ok(TransitionOutcome::Applied)
    }
}
