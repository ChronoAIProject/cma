//! Plan the Restart of a stopped Agent on its own Stop, its parents and its log.
use layer2_core::{
    sandbox::{
        store::{
            AgentControlStoreError, AgentRestartAcceptance, AgentRestartRequest,
            AgentRestartSource, AgentRuntimeLineage, AgentStopReceipt, SandboxStoreError,
        },
        Agent, AgentLogEntry, AgentLogKind,
    },
    seconds_from_rfc3339,
};
use mongodb::bson::Document;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::restart_pin::rules::EffectRuntime;
use crate::{
    agent_control_errors::{stop_error, store_error},
    agent_control_lineage::snapshot::ControlSnapshot,
    agent_restart_predecessor::evidence,
    agent_restart_work::restart_operation_id,
    agent_runtime_attachment::rules::stream_accepted,
    agent_stop_evidence::{
        read_owner_stop_acknowledgement, read_rollback_stop_evidence,
        rules::{required_value, stop_source},
        StopParts, OWNER_STOP_ACKNOWLEDGEMENT,
    },
    agent_stop_runtime::{qualify_restart_runtime, start},
    conversation_checkpoint_storage::{finish_published_text, read as read_checkpoint},
};

pub mod rules;
use rules::{
    acknowledgement_named, entry_place, first_message, interruption_proved, next_incarnation,
    output_retained, plan_refusal, source_admitted, target_stopped, FirstMessage, InterruptedTurn,
    KeptOutput, ParentRevisions, PlanRefusal, RestartGround, RestartParents,
};

/// The next Agent, the acceptance of its Restart and the entries that end its last turn.
pub type RestartPlan = (Agent, AgentRestartAcceptance, Vec<AgentLogEntry>);

/// The stream that a Restart takes over from the kept checkpoint of the same incarnation.
// formal: core — Take over an output only from the present conversation, and only a canonical stream. | BSON and Serde decoder, UUID parser | An output of another incarnation is none. Another text of a stream is corrupt. Also decided by agent_runtime_attachment::rules::stream_accepted. | agent_control_transaction::restart_plan::rules::output_retained
pub fn retained_stream(row: &Document, agent: &Agent) -> Result<Option<Uuid>, SandboxStoreError> {
    let Some(checkpoint) = read_checkpoint(row)? else {
        return Ok(None);
    };
    let kept = KeptOutput {
        conversation: &checkpoint.native_conversation_id,
        incarnation: checkpoint.runtime_generation,
        after: checkpoint.after_seq,
    };
    let conversation = &agent.conversation;
    let retained = output_retained(
        &kept,
        conversation.conversation_id.as_deref(),
        conversation.runtime_generation,
        conversation.last_seq,
    );
    let Some(output) = checkpoint.output.filter(|_| retained) else {
        return Ok(None);
    };
    match Uuid::parse_str(&output.stream_id) {
        Ok(id) if stream_accepted(id.as_u128(), id.to_string() == output.stream_id) => Ok(Some(id)),
        _ => Err(SandboxStoreError::Corrupt(
            "invalid retained Restart stream".into(),
        )),
    }
}

/// The source of a Restart when it still names what is stored.
// formal: core — Admit a source only on ready parents and only when it is what is stored. | BSON and Serde decoder, Layer 2 aggregates | A competing admission consumes the proof of the Stop. A request that is out of date is refused before a missing proof is reported. Also decided by agent_control_transaction::restart_plan::rules::target_stopped and agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_plan::rules::source_admitted
pub fn qualify_source<'a, R: Clone + DeserializeOwned>(
    current: &ControlSnapshot,
    request: &'a AgentRestartRequest,
    parts: StopParts<R>,
) -> Result<&'a AgentRestartSource, AgentControlStoreError> {
    let (agent, target) = (&current.agent, &request.target);
    if !target_stopped(
        target.expected_status,
        agent.status,
        target.expected_revision,
        agent.revision,
    ) {
        return Err(AgentControlStoreError::Conflict);
    }
    let source = required_value(
        request.observed_process.as_ref(),
        AgentControlStoreError::RestartEvidenceRequired,
    )?;
    let stop = stored_stop(current, source, parts)?;
    let runtime = qualify_restart_runtime(&current.row, agent, &current.sandbox, &stop)
        .map_err(stop_error)?;
    let stored = stored_ground(current, &stop, runtime.as_ref());
    if source_admitted(&parents(current), &stored, &named_ground(source)) {
        Ok(source)
    } else {
        Err(AgentControlStoreError::Conflict)
    }
}

/// The Stop that the row proves: the acknowledged one, or without it that of a stopped Restart.
// formal: core — Read the acknowledged Stop when the row has one, and the stopped Restart only without it. | BSON and Serde decoder | An absent proof is reported as required evidence. Also decided by agent_control_transaction::restart_plan::rules::acknowledgement_named and agent_stop_evidence::rules::required_value. | agent_stop_evidence::rules::stop_source
fn stored_stop<R: Clone + DeserializeOwned>(
    current: &ControlSnapshot,
    source: &AgentRestartSource,
    parts: StopParts<R>,
) -> Result<AgentStopReceipt, AgentControlStoreError> {
    let (row, agent) = (&current.row, &current.agent);
    let missing = || AgentControlStoreError::RestartEvidenceRequired;
    stop_source(
        row.get(OWNER_STOP_ACKNOWLEDGEMENT),
        |_| {
            let kept = read_owner_stop_acknowledgement(row, agent, parts).map_err(stop_error)?;
            let kept = required_value(kept, missing())?;
            let names = (kept.conversation_id.as_str(), kept.worktree_id.as_str());
            if acknowledgement_named(names, &source.conversation_id, agent.worktree_id.as_str()) {
                Ok(kept.stop)
            } else {
                Err(AgentControlStoreError::Conflict)
            }
        },
        || {
            let stop = read_rollback_stop_evidence(row, agent, parts).map_err(stop_error)?;
            required_value(stop.map(|(stop, _)| stop), missing())
        },
    )
}

// formal: blocked — Observe the parents of a Restart. | Layer 2 Workspace and Sandbox | Both states are copied, and the credential, the operation and the capture are read as present or absent. | restart_plan::a_restart_needs_its_own_stop_and_ready_parents
fn parents(current: &ControlSnapshot) -> RestartParents {
    let sandbox = &current.sandbox;
    RestartParents {
        workspace: current.workspace.status,
        sandbox: sandbox.status,
        credential: sandbox.credential.delivered,
        operation: sandbox.in_flight_operation().is_some(),
        capture: sandbox.lifecycle.checkpoint_capture.is_some(),
    }
}

// formal: blocked — Borrow what is stored for the rules. | Layer 2 aggregates | Each text is borrowed and each revision is copied unchanged. | restart_plan::a_restart_needs_its_own_stop_and_ready_parents
fn stored_ground<'a>(
    current: &'a ControlSnapshot,
    stop: &'a AgentStopReceipt,
    runtime: Option<&'a AgentRuntimeLineage>,
) -> RestartGround<'a> {
    RestartGround {
        conversation: current.agent.conversation.conversation_id.as_deref(),
        stop: evidence(stop),
        runtime: runtime.map(start),
        revisions: ParentRevisions {
            worktree: current.worktree.revision,
            workspace: current.workspace.revision,
            sandbox: current.sandbox.revision,
        },
    }
}

// formal: blocked — Borrow the source of a request for the rules. | Layer 2 Restart source | Each text is borrowed and each revision is copied unchanged. | restart_plan::a_restart_needs_its_own_stop_and_ready_parents
fn named_ground(source: &AgentRestartSource) -> RestartGround<'_> {
    let runtime: Option<EffectRuntime<'_>> = source.qualified_runtime.as_ref().map(start);
    RestartGround {
        conversation: Some(&source.conversation_id),
        stop: evidence(&source.stop),
        runtime,
        revisions: ParentRevisions {
            worktree: source.worktree_revision,
            workspace: source.workspace_revision,
            sandbox: source.sandbox_revision,
        },
    }
}

/// The places in the log that have to prove the interrupted turn of an open first message.
// formal: core — Name three places only for an open first message whose turn has ended. | Layer 2 Agent | Without an open first message nothing has to be proved. | agent_control_transaction::restart_plan::rules::first_message
pub fn interrupted_places(agent: &Agent) -> Result<Option<[u64; 3]>, AgentControlStoreError> {
    let conversation = &agent.conversation;
    let first = conversation.first_message.as_ref();
    let open = first.is_some_and(|first| !first.is_terminal());
    match first_message(
        open,
        agent.owner_restart_first_message_turn(),
        conversation.active_turn.is_some(),
        conversation.last_seq,
    ) {
        FirstMessage::Settled => Ok(None),
        FirstMessage::Unsettled => Err(AgentControlStoreError::RestartTurnUnsettled),
        FirstMessage::Interrupted {
            started,
            ended,
            stopped,
        } => Ok(Some([started, ended, stopped])),
    }
}

/// The interrupted turn of the first message when these entries prove it.
// formal: core — Accept the turn only with its start, its interruption and the Stop of the owner. | Layer 2 log entries and timestamp decoder | Fewer or more than three entries prove nothing. | agent_control_transaction::restart_plan::rules::interruption_proved
pub fn interrupted_turn(
    agent: &Agent,
    turn: u64,
    entries: &[AgentLogEntry],
) -> Result<u64, AgentControlStoreError> {
    let [started, ended, stopped] = entries else {
        return Err(AgentControlStoreError::RestartTurnUnsettled);
    };
    let log = InterruptedTurn {
        started: started_turn(&started.kind),
        ended: ended_turn(&ended.kind),
        reason: stop_reason(&stopped.kind),
        stopped: &stopped.appended_at,
        ended_at: seconds_from_rfc3339(&ended.appended_at),
        stopped_at: seconds_from_rfc3339(&stopped.appended_at),
    };
    if interruption_proved(turn, &log, agent.stopped_at.as_deref()) {
        Ok(turn)
    } else {
        Err(AgentControlStoreError::RestartTurnUnsettled)
    }
}

// formal: blocked — Name the turn that an entry starts. | Layer 2 log entry | The verifier does not see the kinds of an entry; the test gives every other kind. | restart_plan::an_entry_of_another_kind_proves_nothing
fn started_turn(kind: &AgentLogKind) -> Option<u64> {
    match kind {
        AgentLogKind::TurnStarted { turn_sequence, .. } => Some(*turn_sequence),
        _ => None,
    }
}

// formal: blocked — Name the turn that an entry interrupts. | Layer 2 log entry | The verifier does not see the kinds of an entry; the test gives every other kind. | restart_plan::an_entry_of_another_kind_proves_nothing
fn ended_turn(kind: &AgentLogKind) -> Option<u64> {
    match kind {
        AgentLogKind::TurnInterrupted { turn_sequence } => Some(*turn_sequence),
        _ => None,
    }
}

// formal: blocked — Name the reason of a Stop entry. | Layer 2 log entry | The verifier does not see the kinds of an entry; the test gives every other kind. | restart_plan::an_entry_of_another_kind_proves_nothing
fn stop_reason(kind: &AgentLogKind) -> Option<&str> {
    match kind {
        AgentLogKind::Stopped { reason } => Some(reason),
        _ => None,
    }
}

/// Plan the restarting Agent, its acceptance and its log entries.
// formal: core — Reserve the next incarnation and the planned Agent for the Stop of this source. | Layer 2 Restart plan, BSON and Serde decoder | The incarnation is checked before Layer 2 plans. The published text of the last turn is ended with it. The acceptance reserves the successor; Ready advances the Agent log and the published conversation together after a verified attachment. Also decided by agent_stop_evidence::rules::required_value. | agent_control_transaction::restart_plan::rules::next_incarnation
pub fn plan_transition(
    current: &ControlSnapshot,
    request: &AgentRestartRequest,
    source: &AgentRestartSource,
    interrupted: Option<u64>,
) -> Result<RestartPlan, AgentControlStoreError> {
    let agent = &current.agent;
    let incarnation = required_value(
        next_incarnation(agent.conversation.runtime_generation),
        AgentControlStoreError::Conflict,
    )?;
    let (mut next, events) = planned_agent(current, &request.requested_at, interrupted)?;
    let mut logs = planned_entries(agent, &next, &request.requested_at, events);
    finish_published_text(&current.row, agent, &mut next, &mut logs).map_err(store_error)?;
    let acceptance = AgentRestartAcceptance {
        operation_id: restart_operation_id(&request.claim),
        agent_id: agent.id.clone(),
        worktree_id: agent.worktree_id.clone(),
        revision: next.revision,
        accepted_at: request.requested_at.clone(),
        source: Some(source.clone()),
        next_incarnation: incarnation,
        predecessor_stop_operation: source.stop.operation_id.clone(),
    };
    Ok((next, acceptance, logs))
}

// formal: core — Plan with the interrupted turn when there is one, and name the refusal of Layer 2. | Layer 2 Restart plan | Layer 2 judges the Agent and its Worktree. | agent_control_transaction::restart_plan::rules::plan_refusal
fn planned_agent(
    current: &ControlSnapshot,
    at: &str,
    interrupted: Option<u64>,
) -> Result<(Agent, Vec<AgentLogKind>), AgentControlStoreError> {
    let agent = &current.agent;
    let planned = match interrupted {
        Some(turn) => {
            agent.plan_owner_restart_after_interruption(&current.worktree, at.to_owned(), turn)
        }
        None => agent
            .plan_owner_restart(&current.worktree, at.to_owned())
            .map(|(next, interruption)| (next, interruption.into_iter().collect())),
    };
    let active = agent.conversation.active_turn.is_some();
    planned.map_err(|_| match plan_refusal(interrupted.is_some(), active) {
        PlanRefusal::TurnUnsettled => AgentControlStoreError::RestartTurnUnsettled,
        PlanRefusal::Conflict => AgentControlStoreError::Conflict,
    })
}

// formal: core — Give each event the next place in the log. | Layer 2 log entry | Each entry names the next Agent and the time of the request. | agent_control_transaction::restart_plan::rules::entry_place
fn planned_entries(
    agent: &Agent,
    next: &Agent,
    at: &str,
    events: Vec<AgentLogKind>,
) -> Vec<AgentLogEntry> {
    let (last, planned) = (agent.conversation.last_seq, next.conversation.last_seq);
    let mut entries = Vec::with_capacity(events.len());
    for (index, kind) in (0..).zip(events) {
        let Some(seq) = entry_place(last, planned, index) else {
            break;
        };
        entries.push(AgentLogEntry {
            agent_id: next.id.clone(),
            seq,
            appended_at: at.to_owned(),
            kind,
        });
    }
    entries
}
