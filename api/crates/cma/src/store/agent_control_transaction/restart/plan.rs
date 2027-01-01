pub(in crate::store) use super::super::restart_cancel::read_rollback_stop_evidence;
use super::*;
use crate::sandbox::worker::fenced_timeout::RESTART_AGENT_ROLLBACK_HEADROOM_MS;
use crate::store::agent_control_attempt::{Body, Completion, Stage};
use crate::store::{
    agent_control_receipt::read_owner_stop_acknowledgement, agent_log_segments::capture,
};
use cma_am_mongo_primitives::guarded::{
    check_fence, transition_with_fence_where, FenceCheck, TransitionOutcome,
};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, SandboxStatus, WorkspaceStatus};
use layer3_adapter::wire::v4::{MutationProvenance, RestartAgentPayload, RestartAgentRequest};
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::Document;
use serde::{Deserialize, Serialize};

pub(in crate::store) const PINNED_RESTART_DISPATCH: &str = "agent_restart_dispatch";
pub(in crate::store) const SETTLED_RESTART_DISPATCH: &str = "agent_restart_open_qualification";
pub(in crate::store) const ACTIVE_RESTART_STREAM: &str = "control_restart_stream_v1";
pub(in crate::store) const ACTIVE_RESTART_RELAY_PREDECESSOR: &str =
    "control_restart_relay_predecessor";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PinnedRestartDispatch {
    pub(crate) operation_id: String,
    pub(crate) write_fence: u64,
    pub(crate) payload_sha256: String,
    pub(crate) payload: RestartAgentPayload,
    pub(crate) provenance: MutationProvenance,
    pub(crate) attachment: AgentOpenRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stream_id: Option<uuid::Uuid>,
}

impl PinnedRestartDispatch {
    pub(crate) fn request(&self) -> RestartAgentRequest {
        RestartAgentRequest::new_v4(
            self.write_fence,
            self.payload.clone(),
            self.provenance.clone(),
        )
    }

    pub(super) fn matches(&self, agent: &Agent, lease: &ActiveOpLease) -> bool {
        let conversation_id: &str = self.payload.agent.conversation_id.0.as_ref();
        self.operation_id == lease.op_id
            && self.write_fence >= lease.originating_fence()
            && self.write_fence <= lease.op_fence
            && self.provenance.originating_fence == lease.originating_fence()
            && self.provenance.runtime.sandbox_id == agent.sandbox_id.as_str()
            && self.provenance.workspace_id.as_deref() == Some(agent.workspace_id.as_str())
            && self.payload.agent.agent_id.as_str() == agent.id.as_str()
            && Some(conversation_id) == agent.conversation.conversation_id.as_deref()
            && self.payload.rt_op_id
                == lease
                    .effect_keys(agent.id.as_str())
                    .supervisor_operation_key("restart_agent")
                    .as_str()
            && self.attachment.operation_id == self.payload.rt_op_id
            && self.attachment.options.slot == self.payload.agent.agent_id
            && self.attachment.resume_conversation.as_deref() == Some(conversation_id)
            && self.attachment.has_valid_sha256()
            && self.stream_id.is_none_or(|id| !id.is_nil())
            && layer2_core::profiles::content_digest(&self.payload)
                .is_ok_and(|digest| digest == self.payload_sha256)
    }
}

impl MongoSandboxStore {
    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        use layer2_core::sandbox::lifecycle::OpExecPhase;

        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        if lease.op_kind != MajorOpKind::RestartAgent
            || lease.phase != OpExecPhase::Executing
            || request.authority_fence != lease.op_fence
            || request.request.agent.agent_id.as_str() != agent.id.as_str()
            || attachment.options.slot != request.request.agent.agent_id
        {
            return Err(SandboxStoreError::Conflict);
        }
        let provenance = request.provenance.ok_or(SandboxStoreError::Conflict)?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartDispatch,
                (
                    self,
                    agent,
                    lease,
                    &request.request,
                    &attachment,
                    &provenance,
                ),
                |&(store, agent, lease, request, attachment, provenance), scope| {
                    Box::pin(async move {
                        let tx = scope.release();
                        if check_fence(&store.agents, tx, agent.id.as_str(), lease.op_fence).await?
                            != FenceCheck::Current
                        {
                            return Ok(Body::Unchanged(None));
                        }
                        store.fence_agent_effect_transaction(&agent.id, tx).await?;
                        let revision = signed(agent.revision, "Restart Agent revision")
                            .map_err(SandboxStoreError::Corrupt)?;
                        let cutoff = doc! {"$subtract": ["$op_lease.deadline_at_ms", RESTART_AGENT_ROLLBACK_HEADROOM_MS]};
                        let mut custody = doc! {
                            "_id": agent.id.as_str(), "revision": revision, "status": "restarting",
                            "owner": agent.owner.as_str(),
                            "op_lease.lease_until_ms": {"$type": ["long", "int"]},
                        };
                        let lease_min = insert_renewed_lease_filter(&mut custody, lease)?;
                        custody.insert("$expr", doc! {"$and": [
                            lease_min,
                            {"$gt": ["$op_lease.lease_until_ms", {"$toLong": "$$NOW"}]},
                            {"$gt": [cutoff, {"$toLong": "$$NOW"}]},
                        ]});
                        let Some(row) = store
                            .agents
                            .find_one(custody.clone())
                            .session(&mut *tx)
                            .await?
                        else {
                            return Ok(Body::Unchanged(None));
                        };
                        let work =
                            crate::store::agent_control_transaction::restart_dispatch::read_work(
                                &row, agent,
                            )?;
                        let source = work
                            .acceptance
                            .source
                            .as_ref()
                            .ok_or(SandboxStoreError::Conflict)?;
                        let runtime = source.runtime();
                        if provenance.runtime.sandbox_id != runtime.sandbox_id.as_str()
                            || provenance.runtime.generation != runtime.generation
                            || provenance.runtime.home_identity != runtime.home_identity
                            || provenance.runtime.boot_id != runtime.boot_id
                        {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        let existing = row.get(PINNED_RESTART_DISPATCH);
                        if existing.is_none() && store.credit_standing().is_some() {
                            let parent_row = store.sandboxes.find_one(doc! {"_id": agent.sandbox_id.as_str()})
                                .session(&mut *tx).await?.ok_or(SandboxStoreError::NotFound)?;
                            let parent = crate::store::sandboxes::read_sandbox(&parent_row)?;
                            if parent.owner != agent.owner {
                                return Err(SandboxStoreError::Conflict.into());
                            }
                            store.check_cached_credit(tx, &parent).await??;
                        }
                        let mut pinned = match existing {
                            Some(value) => mongodb::bson::deserialize_from_bson::<
                                PinnedRestartDispatch,
                            >(value.clone())
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                            None => PinnedRestartDispatch {
                                operation_id: lease.op_id.clone(),
                                write_fence: lease.op_fence,
                                payload_sha256: layer2_core::profiles::content_digest(&request)
                                    .map_err(|error| {
                                        SandboxStoreError::Corrupt(error.to_string())
                                    })?,
                                payload: request.clone(),
                                provenance: provenance.clone(),
                                attachment: attachment.clone(),
                                stream_id: None,
                            },
                        };
                        if pinned.provenance != *provenance || !pinned.matches(agent, lease) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        pinned.write_fence = lease.op_fence;
                        // Restart opens a new conversation incarnation with a fresh output stream.
                        // Clear predecessor streams also held by dispatches pinned before this change.
                        pinned.stream_id = None;
                        let stored = record_bson(&pinned).map_err(SandboxStoreError::Corrupt)?;
                        let mut predicate: Document = custody.clone();
                        predicate.remove("_id");
                        predicate.remove("status");
                        let result = transition_with_fence_where(
                            &store.agents,
                            tx,
                            agent.id.as_str(),
                            lease.op_fence,
                            "restarting",
                            predicate,
                            doc! {"$set": {
                                (PINNED_RESTART_DISPATCH): &stored,
                            }},
                        )
                        .await?;
                        if result != TransitionOutcome::Applied {
                            return Ok(Body::Unchanged(None));
                        }
                        Ok(Body::Write((pinned, custody, stored)))
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed((pinned, _, _)) => Ok(Some(pinned)),
            Completion::Unknown {
                write: (pinned, custody, stored),
                error,
                ..
            } => {
                let mut filter = custody;
                filter.insert(PINNED_RESTART_DISPATCH, stored);
                if self
                    .agents
                    .find_one(filter)
                    .projection(doc! {"_id": 1})
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(fail)?
                    .is_some()
                {
                    Ok(Some(pinned))
                } else {
                    Err(fail(error))
                }
            }
        }
    }
}

pub(super) fn retained_stream(
    row: &Document,
    agent: &Agent,
) -> Result<Option<uuid::Uuid>, SandboxStoreError> {
    let checkpoint = crate::store::agent_conversation_store::checkpoint::read(row)?;
    let Some(output) = checkpoint
        .filter(|checkpoint| {
            Some(checkpoint.runtime_generation) == agent.conversation.runtime_generation
                && Some(checkpoint.native_conversation_id.as_str())
                    == agent.conversation.conversation_id.as_deref()
                && checkpoint.after_seq <= agent.conversation.last_seq
        })
        .and_then(|checkpoint| checkpoint.output)
    else {
        return Ok(None);
    };
    uuid::Uuid::parse_str(&output.stream_id)
        .ok()
        .filter(|id| !id.is_nil() && id.to_string() == output.stream_id)
        .map(Some)
        .ok_or_else(|| SandboxStoreError::Corrupt("invalid retained Restart stream".into()))
}

pub(super) async fn plan(
    store: &MongoSandboxStore,
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    scope: &mut TransactionScope<'_>,
) -> Result<(Agent, AgentRestartAcceptance, Vec<AgentLogEntry>), ApplyError> {
    let source = qualify_source(current, request).map_err(ApplyError::Domain)?;
    let historical_turn = qualify_interrupted_first_message(store, &current.agent, scope).await?;
    plan_transition(current, request, source, historical_turn).map_err(ApplyError::Domain)
}

fn qualify_source<'a>(
    current: &ControlSnapshot,
    request: &'a AgentRestartRequest,
) -> Result<&'a AgentRestartSource, AgentControlStoreError> {
    let agent = &current.agent;
    // A competing admission consumes the Stop witness. Reject stale requests
    // before classifying evidence missing from a current Stopped Agent.
    if request.target.expected_status != AgentStatus::Stopped
        || agent.status != AgentStatus::Stopped
        || agent.revision != request.target.expected_revision
    {
        return Err(AgentControlStoreError::Conflict);
    }
    let source = request
        .observed_process
        .as_ref()
        .ok_or(AgentControlStoreError::RestartEvidenceRequired)?;
    let sandbox = &current.sandbox;
    let stored = if current.row.contains_key(OWNER_STOP_ACKNOWLEDGEMENT) {
        let evidence = read_owner_stop_acknowledgement(&current.row, agent)
            .map_err(map_stop_error)?
            .ok_or(AgentControlStoreError::RestartEvidenceRequired)?;
        if evidence.conversation_id != source.conversation_id
            || evidence.worktree_id != agent.worktree_id
        {
            return Err(AgentControlStoreError::Conflict);
        }
        evidence.stop
    } else {
        read_rollback_stop_evidence(&current.row, agent)
            .map_err(map_stop_error)?
            .map(|(stop, _)| stop)
            .ok_or(AgentControlStoreError::RestartEvidenceRequired)?
    };
    let qualified_runtime = crate::store::agent_stop_runtime::qualify_restart_runtime(
        &current.row,
        agent,
        sandbox,
        &stored,
    )
    .map_err(map_stop_error)?;
    if current.workspace.status != WorkspaceStatus::Ready
        || sandbox.status != SandboxStatus::Active
        || !sandbox.credential.delivered
        || sandbox.in_flight_operation().is_some()
        || sandbox.lifecycle.checkpoint_capture.is_some()
        || qualified_runtime != source.qualified_runtime
        || current.worktree.revision != source.worktree_revision
        || current.workspace.revision != source.workspace_revision
        || sandbox.revision != source.sandbox_revision
        || agent.conversation.conversation_id.as_ref() != Some(&source.conversation_id)
        || stored != source.stop
    {
        return Err(AgentControlStoreError::Conflict);
    }
    Ok(source)
}

fn map_stop_error(error: SandboxStoreError) -> AgentControlStoreError {
    match error {
        SandboxStoreError::Conflict => AgentControlStoreError::Conflict,
        other => store_error(other),
    }
}

async fn qualify_interrupted_first_message(
    store: &MongoSandboxStore,
    agent: &Agent,
    scope: &mut TransactionScope<'_>,
) -> Result<Option<u64>, ApplyError> {
    if agent
        .conversation
        .first_message
        .as_ref()
        .is_none_or(|first| first.is_terminal())
    {
        return Ok(None);
    }
    let unsettled = || ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled);
    let turn = agent
        .owner_restart_first_message_turn()
        .ok_or_else(unsettled)?;
    if agent.conversation.active_turn.is_some() {
        return Err(unsettled());
    }
    let head = agent.conversation.last_seq;
    let interrupted = head
        .checked_sub(1)
        .filter(|seq| *seq > turn)
        .ok_or_else(unsettled)?;
    let captured = capture::capture_transaction(store.logs(), agent, scope)
        .await
        .map_err(log_error)?;
    let entries =
        capture::points_transaction(store.logs(), &captured, &[turn, interrupted, head], scope)
            .await
            .map_err(log_error)?;
    let [started, ended, stopped] = entries.as_slice() else {
        return Err(unsettled());
    };
    if !matches!(started.kind, AgentLogKind::TurnStarted { turn_sequence, .. } if turn_sequence == turn)
        || !matches!(ended.kind, AgentLogKind::TurnInterrupted { turn_sequence } if turn_sequence == turn)
        || !matches!(&stopped.kind, AgentLogKind::Stopped { reason } if reason == "owner")
        || agent.stopped_at.as_deref() != Some(stopped.appended_at.as_str())
        || layer2_core::seconds_from_rfc3339(&ended.appended_at)
            .zip(layer2_core::seconds_from_rfc3339(&stopped.appended_at))
            .is_none_or(|(ended_at, stopped_at)| ended_at > stopped_at)
    {
        return Err(unsettled());
    }
    Ok(Some(turn))
}

fn plan_transition(
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    source: &AgentRestartSource,
    historical_turn: Option<u64>,
) -> Result<(Agent, AgentRestartAcceptance, Vec<AgentLogEntry>), AgentControlStoreError> {
    let agent = &current.agent;
    let next_incarnation = agent
        .conversation
        .runtime_generation
        .and_then(|generation| generation.checked_add(1))
        .ok_or(AgentControlStoreError::Conflict)?;
    let (mut next, events) = match historical_turn {
        Some(turn) => agent
            .plan_owner_restart_after_interruption(
                &current.worktree,
                request.requested_at.clone(),
                turn,
            )
            .map_err(|_| AgentControlStoreError::RestartTurnUnsettled)?,
        None => {
            let (next, interruption) = agent
                .plan_owner_restart(&current.worktree, request.requested_at.clone())
                .map_err(|_| {
                    if agent.conversation.active_turn.is_some() {
                        AgentControlStoreError::RestartTurnUnsettled
                    } else {
                        AgentControlStoreError::Conflict
                    }
                })?;
            (next, interruption.into_iter().collect())
        }
    };
    let mut logs = (agent.conversation.last_seq..next.conversation.last_seq)
        .zip(events)
        .map(|(previous, kind)| AgentLogEntry {
            agent_id: next.id.clone(),
            seq: previous + 1,
            appended_at: request.requested_at.clone(),
            kind,
        })
        .collect();
    crate::store::agent_conversation_store::checkpoint::finish_published_text(
        &current.row,
        agent,
        &mut next,
        &mut logs,
    )
    .map_err(store_error)?;
    // The acceptance reserves the successor; Ready advances the Agent log and
    // the published conversation generation together after verified attachment.
    let acceptance = AgentRestartAcceptance {
        operation_id: receipts::operation_id(&request.claim),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        revision: next.revision,
        accepted_at: request.requested_at.clone(),
        source: Some(source.clone()),
        next_incarnation,
        predecessor_stop_operation: source.stop.operation_id.clone(),
    };
    Ok((next, acceptance, logs))
}

pub(super) async fn settle_historical_first_message(
    store: &MongoSandboxStore,
    current: &Agent,
    logs: &[AgentLogEntry],
    session: &mut mongodb::ClientSession,
) -> Result<(), ApplyError> {
    crate::store::agent_commands::reconcile::settle_interrupted_first_message(
        store, current, logs, session,
    )
    .await
    .map_err(|error| match error {
        crate::store::agent_commands::ApplyError::Driver(error) => ApplyError::Driver(error),
        crate::store::agent_commands::ApplyError::Domain(_) => {
            ApplyError::Domain(AgentControlStoreError::RestartTurnUnsettled)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::agent_conversation_store::checkpoint;
    use crate::store::agent_log_segments::mongo_tests::fixtures;
    use layer2_core::sandbox::{store::AgentMessageCheckpoint, AgentUpdateOutcome};
    use layer3_adapter::RuntimeOutputSource;

    #[test]
    fn restart_collects_stream_only_from_the_retained_conversation_generation() {
        let mut agent = fixtures::agent();
        agent.conversation.conversation_id = Some("retained-conversation".into());
        agent.conversation.runtime_generation = Some(7);
        let stream = uuid::Uuid::parse_str("93111111-1111-4111-8111-111111111111").unwrap();
        let checkpoint = AgentMessageCheckpoint {
            version: 1,
            update_id: "93111111-1111-4111-8111-111111111112".into(),
            update_fingerprint: "a".repeat(64),
            native_conversation_id: "retained-conversation".into(),
            runtime_generation: 7,
            active_turn: None,
            after_seq: agent.conversation.last_seq,
            assembly: Default::default(),
            outcome: AgentUpdateOutcome {
                appended: vec![],
                turn_closed: false,
            },
            output: Some(RuntimeOutputSource {
                stream_id: stream.to_string(),
                cursor: 3,
                native_conversation_id: "retained-conversation".into(),
                payload_sha256: "b".repeat(64),
            }),
        };
        let mut row = Document::new();
        checkpoint::set_field(&mut row, &checkpoint).unwrap();
        assert_eq!(retained_stream(&row, &agent).unwrap(), Some(stream));
        agent.conversation.runtime_generation = Some(8);
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
        agent.conversation.runtime_generation = Some(7);
        agent.conversation.conversation_id = Some("replacement-conversation".into());
        assert_eq!(retained_stream(&row, &agent).unwrap(), None);
    }
}
