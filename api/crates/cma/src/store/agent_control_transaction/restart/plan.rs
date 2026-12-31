pub(in crate::store) use super::super::restart_cancel::read_rollback_stop_evidence;
use super::*;
use crate::store::agent_control_attempt::{Stage, FENCE_EFFECT};
use crate::store::{
    agent_control_receipt::read_owner_stop_acknowledgement, agent_log_segments::capture,
};
use cma_core_store::agent_control_transaction::restart_pin::{self, RestartPin};
pub(in crate::store) use cma_core_store::agent_restart_dispatch::{
    PinnedRestartDispatch, ACTIVE_RESTART_RELAY_PREDECESSOR, ACTIVE_RESTART_STREAM,
    PINNED_RESTART_DISPATCH, SETTLED_RESTART_DISPATCH,
};
use layer2_core::sandbox::{AgentLogEntry, AgentLogKind, SandboxStatus, WorkspaceStatus};
use layer3_adapter::wire::v4::RestartAgentRequest;
use layer3_adapter::AgentOpenRequest;
use mongodb::bson::Document;

impl MongoSandboxStore {
    pub(crate) async fn pin_scoped_restart_dispatch(
        &self,
        agent: &Agent,
        lease: &ActiveOpLease,
        request: RestartAgentRequest,
        attachment: AgentOpenRequest,
    ) -> Result<Option<PinnedRestartDispatch>, SandboxStoreError> {
        let pin = RestartPin::admitted(agent, lease, &request, &attachment)?;
        let completion = self
            .run_agent_control_transaction(
                &agent.id,
                lease,
                Stage::RestartDispatch,
                (self, &pin),
                |&(store, pin), scope| {
                    Box::pin(pin.write((store, store.core()), FENCE_EFFECT, scope))
                },
            )
            .await?;
        restart_pin::finish(self.core(), completion).await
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
        operation_id: restart_operation_id(&request.claim),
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
