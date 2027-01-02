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
use cma_core_store::operation_rules::restart_pin_rules::{
    pin_confirmation, pin_effect, pin_identity, PinCommit, PinConfirmation, PinEffect, PinIdentity,
    StoredPin,
};
use cma_operation_runner::fenced_timeout::restart_credit_rules::{dispatch_credit, DispatchCredit};
use cma_operation_runner::fenced_timeout::restart_dispatch_rules::{
    dispatch_step, DispatchFacts, DispatchStep,
};
use cma_operation_runner::fenced_timeout::restart_store_rules::{
    restart_pin_entry, restart_pin_provenance, restart_pin_runtime, RestartPinProvenance,
    RestartPinRuntime,
};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, SandboxStatus, WorkspaceStatus};
use layer3_adapter::wire::v4::{
    MutationProvenance, RestartAgentPayload, RestartAgentRequest, RuntimeIdentity,
};
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::{Bson, Document};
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

    // formal: blocked — Compare the original pin identity using the retained attachment seal and payload digest. | SHA-256 | Observe the exact retained payload and attachment, then pass the identities to the Core Store rule. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::pin_tests::restart_pin_lost_commit_requires_raw_current_fence_and_no_predecessor_stream
    pub(super) fn matches(&self, agent: &Agent, lease: &ActiveOpLease) -> bool {
        let effect = lease
            .effect_keys(agent.id.as_str())
            .supervisor_operation_key("restart_agent");
        let digest = layer2_core::profiles::content_digest(&self.payload).ok();
        pin_identity(
            PinIdentity {
                operation: &lease.op_id,
                origin: lease.originating_fence(),
                writer: lease.op_fence,
                sandbox: agent.sandbox_id.as_str(),
                workspace: agent.workspace_id.as_str(),
                agent: agent.id.as_str(),
                conversation: agent.conversation.conversation_id.as_deref(),
                effect: effect.as_str(),
            },
            StoredPin {
                operation: &self.operation_id,
                write_fence: self.write_fence,
                provenance_fence: self.provenance.originating_fence,
                sandbox: &self.provenance.runtime.sandbox_id,
                workspace: self.provenance.workspace_id.as_deref(),
                slot: self.payload.agent.agent_id.as_str(),
                conversation: self.payload.agent.conversation_id.0.as_ref(),
                effect: &self.payload.rt_op_id,
                attachment_key: &self.attachment.operation_id,
                attachment_slot: self.attachment.options.slot.as_str(),
                resume: self.attachment.resume_conversation.as_deref(),
                attachment_sealed: self.attachment.has_valid_sha256(),
                stream: self.stream_id.map(|id| id.as_u128()),
                payload_sha256: &self.payload_sha256,
                computed_sha256: digest.as_deref(),
            },
        )
    }
}

// formal: no decision — Borrow the four original coordinates of the recorded runtime.
fn restart_pin_target(runtime: &RuntimeIdentity) -> RestartPinRuntime<'_> {
    let RuntimeIdentity {
        sandbox_id,
        generation,
        home_identity,
        boot_id,
    } = runtime;
    RestartPinRuntime {
        sandbox: sandbox_id,
        generation: *generation,
        home: home_identity,
        boot: boot_id,
    }
}

// formal: no decision — Borrow the original runtime, fence and optional Workspace.
fn restart_pin_origin(provenance: &MutationProvenance) -> RestartPinProvenance<'_> {
    let MutationProvenance {
        originating_fence,
        runtime,
        workspace_id,
    } = provenance;
    RestartPinProvenance {
        originating_fence: *originating_fence,
        runtime: restart_pin_target(runtime),
        workspace: workspace_id.as_deref(),
    }
}

impl MongoSandboxStore {
    // formal: blocked — Pin and confirm the original Restart dispatch under live write custody. | async MongoDB transaction and BSON | Execute the checked pin and credit actions in one session and observe the exact written BSON under majority custody after an uncertain commit. | store::sandbox_mongo_integration_tests::agent_transaction_tests::control_restart_tests::pin_tests::restart_pin_lost_commit_requires_raw_current_fence_and_no_predecessor_stream
    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        let fail = |error: mongodb::error::Error| SandboxStoreError::Unavailable(error.to_string());
        let provenance = restart_pin_entry(
            lease.op_kind,
            lease.phase,
            lease.op_fence,
            request.authority_fence,
            agent.id.as_str(),
            request.request.agent.agent_id.as_str(),
            attachment.options.slot.as_str(),
            request.provenance.as_ref(),
        )
        .ok_or(SandboxStoreError::Conflict)?;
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
                    provenance,
                ),
                |&(store, agent, lease, request, attachment, provenance), scope| {
                    Box::pin(async move {
                        let tx = scope.release();
                        let mut facts = DispatchFacts::<Document, Bson, PinnedRestartDispatch> {
                            fence: None, owner_fenced: false, row: None, runtime: None,
                            stored: None, credit: None, pin: None, matches: None, written: None,
                        };
                        if let DispatchStep::CheckFence = dispatch_step(&facts) {
                            facts.fence = Some(check_fence(
                                &store.agents, tx, agent.id.as_str(), lease.op_fence,
                            ).await? == FenceCheck::Current);
                        }
                        if let DispatchStep::FenceOwner = dispatch_step(&facts) {
                            store.fence_agent_effect_transaction(&agent.id, tx).await?;
                            facts.owner_fenced = true;
                        } else {
                            return Ok(Body::Unchanged(None));
                        }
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
                        let row = store.agents.find_one(custody.clone()).session(&mut *tx).await?;
                        facts.row = Some(row.as_ref());
                        let DispatchStep::CheckRuntime(row) = dispatch_step(&facts) else {
                            return Ok(Body::Unchanged(None));
                        };
                        let work =
                            crate::store::agent_control_transaction::restart_dispatch::read_claimed_work(
                                row, agent,
                            )?;
                        let source = work
                            .acceptance
                            .source
                            .as_ref()
                            .ok_or(SandboxStoreError::Conflict)?;
                        let runtime = source.runtime();
                        facts.runtime = Some(restart_pin_runtime(
                            restart_pin_target(&provenance.runtime),
                            RestartPinRuntime {
                                sandbox: runtime.sandbox_id.as_str(),
                                generation: runtime.generation,
                                home: &runtime.home_identity,
                                boot: &runtime.boot_id,
                            },
                        ));
                        if matches!(dispatch_step(&facts), DispatchStep::Conflict) {
                            return Err(SandboxStoreError::Conflict.into());
                        }
                        facts.stored = row.get(PINNED_RESTART_DISPATCH);
                        if matches!(dispatch_step(&facts), DispatchStep::CheckCredit) {
                            let standing = store.credit_standing().is_some();
                            let mut parent: Option<Option<layer2_core::sandbox::Sandbox>> = None;
                            let mut credit = None;
                            loop {
                                match dispatch_credit(
                                    facts.stored.is_some(),
                                    standing,
                                    agent.owner.as_str(),
                                    parent.as_ref().map(|observation| {
                                        observation.as_ref().map(|sandbox| sandbox.owner.as_str())
                                    }),
                                    credit.take(),
                                ) {
                                    DispatchCredit::Proceed => break,
                                    DispatchCredit::ReadParent => {
                                        let row = store.sandboxes.find_one(doc! {"_id": agent.sandbox_id.as_str()})
                                            .session(&mut *tx).await?;
                                        parent = Some(row.as_ref().map(crate::store::sandboxes::read_sandbox).transpose()?);
                                    }
                                    DispatchCredit::CheckStanding => {
                                        let Some(Some(parent)) = parent.as_ref() else {
                                            return Err(SandboxStoreError::Conflict.into());
                                        };
                                        credit = Some(store.check_cached_credit(tx, parent).await?);
                                    }
                                    DispatchCredit::MissingParent => return Err(SandboxStoreError::NotFound.into()),
                                    DispatchCredit::OwnerConflict => return Err(SandboxStoreError::Conflict.into()),
                                    DispatchCredit::Refused(error) => return Err(error.into()),
                                }
                            }
                            facts.credit = Some(true);
                        }
                        let mut pinned = match dispatch_step(&facts) {
                            DispatchStep::Decode(value) => mongodb::bson::deserialize_from_bson::<
                                PinnedRestartDispatch,
                            >(value.clone())
                            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))?,
                            DispatchStep::Create => PinnedRestartDispatch {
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
                            _ => return Err(SandboxStoreError::Conflict.into()),
                        };
                        facts.matches = Some(
                            restart_pin_provenance(
                                restart_pin_origin(&pinned.provenance),
                                restart_pin_origin(provenance),
                            ) && pinned.matches(agent, lease),
                        );
                        let ready = dispatch_step(&DispatchFacts {
                            pin: Some(&pinned),
                            ..facts
                        });
                        let DispatchStep::Write(_) = ready else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        let PinEffect::Confirm { fence, stream } = pin_effect(
                            facts.runtime == Some(true),
                            facts.stored,
                            facts.matches,
                            lease.op_fence,
                        ) else {
                            return Err(SandboxStoreError::Conflict.into());
                        };
                        pinned.write_fence = fence;
                        // Restart opens a new conversation incarnation with a fresh output stream.
                        // Clear predecessor streams also held by dispatches pinned before this change.
                        pinned.stream_id = stream.map(uuid::Uuid::from_u128);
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
                        match dispatch_step(&DispatchFacts {
                            pin: Some(&pinned),
                            written: Some(result == TransitionOutcome::Applied),
                            ..facts
                        }) {
                            DispatchStep::Pinned(_) => Ok(Body::Write((pinned, custody, stored))),
                            _ => Ok(Body::Unchanged(None)),
                        }
                    })
                },
            )
            .await?;
        match completion {
            Completion::Unchanged(result) => Ok(result),
            Completion::Committed((pin, _, stored)) => Ok(matches!(
                pin_confirmation(PinCommit::Committed(&pin), &stored, None, Bson::eq),
                PinConfirmation::Dispatch(_),
            )
            .then_some(pin)),
            Completion::Unknown {
                write: (pin, mut custody, stored),
                error,
                ..
            } => {
                if !matches!(
                    pin_confirmation(PinCommit::Unknown(&pin), &stored, None, Bson::eq),
                    PinConfirmation::ReadMajority(_)
                ) {
                    return Err(fail(error));
                }
                custody.insert(PINNED_RESTART_DISPATCH, stored.clone());
                let row = self
                    .agents
                    .find_one(custody)
                    .projection(doc! {(PINNED_RESTART_DISPATCH): 1})
                    .read_concern(ReadConcern::majority())
                    .await
                    .map_err(fail)?;
                // The query retains the original server-time custody guard. Check
                // the raw pin too, since document equality can match array elements.
                let observed = row
                    .as_ref()
                    .and_then(|row| row.get(PINNED_RESTART_DISPATCH));
                match pin_confirmation(PinCommit::Unknown(&pin), &stored, Some(observed), Bson::eq)
                {
                    PinConfirmation::Dispatch(_) => Ok(Some(pin)),
                    _ => Err(fail(error)),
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
