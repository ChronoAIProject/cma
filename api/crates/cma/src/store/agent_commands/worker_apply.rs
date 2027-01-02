use cma_operation_runner::fenced_timeout::turn_claim_rules::{
    turn_interrupt, turn_lane, turn_queue, turn_queue_entry, InterruptLane, InterruptObservation,
    InterruptStep, TurnLaneAction, TurnLaneFacts, TurnQueueAgent, TurnQueueFacts,
};
use cma_operation_runner::fenced_timeout::turn_rules::{
    turn_renewal, turn_selection, Renewal, SelectedCommand, TurnClaim,
};
use layer2_core::sandbox::agent_io::{
    is_bound_trigger_first, AdmittedAgentCommand, AgentActor, AgentCommand, AgentInputOrder,
    AgentResponseStatus, AgentSourceKind, CommandAuthorizationAudit, CommandClaim,
    CommandClaimRequest, CommandLane, CommandLease, CommandLedgerError, InterruptBindReject,
};
use layer2_core::{sandbox::{Agent, AgentStatus, QueuedMessageState}, AgentId};
use mongodb::bson::{doc, Document};
use mongodb::options::InsertOneModel;
use mongodb::ClientSession;

use super::super::agents::read_agent;
use super::super::sandbox_mongo::MongoSandboxStore;
use super::worker::Change;
use super::{records, ApplyError};

pub(in crate::store) async fn apply(
    store: &MongoSandboxStore,
    change: &Change,
    session: &mut ClientSession,
) -> Result<super::worker::TransactionResult, ApplyError> {
    if let Change::Reconcile(id) = change {
        let (command, outcome) = layer2_core::diagnostic_context::DiagnosticContext::current()
            .with_phase("command_reconcile")
            .scope(super::reconcile::apply_observed(store, id, session))
            .await?;
        return Ok((Some(command), Some(outcome)));
    }
    apply_mutation(store, change, session)
        .await
        .map(|command| (command, None))
}

async fn apply_mutation(
    store: &MongoSandboxStore,
    change: &Change,
    session: &mut ClientSession,
) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
    let (claim, now) = match change {
        Change::Reconcile(_) => unreachable!("reconciliation handled before mutations"),
        Change::Claim { request, observed } => {
            return claim_next(store, request, observed.as_ref(), session).await
        }
        Change::Renew { claim, now, .. }
        | Change::Release { claim, now }
        | Change::Reject { claim, now, .. } => (claim, now),
    };
    let (mut command, mut lane, _) = load_claim(store, claim, now, session).await?;
    let revision = command.revision;
    command.revision = match change {
        Change::Renew { expires_at, .. } => {
            let previous = &command.work.lease.as_ref().unwrap().expires_at;
            let next = match turn_renewal(
                layer2_core::seconds_from_rfc3339(previous),
                layer2_core::seconds_from_rfc3339(expires_at),
                revision,
            ) {
                Renewal::Invalid => return Err(CommandLedgerError::Invalid.into()),
                Renewal::Corrupt => return Err(CommandLedgerError::Corrupt.into()),
                Renewal::Extend(next) => next,
            };
            command.work.lease.as_mut().unwrap().expires_at = expires_at.clone();
            lane.lease.as_mut().unwrap().expires_at = expires_at.clone();
            next
        }
        Change::Release { .. } => {
            command.work.lease = None;
            lane.lease = None;
            revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?
        }
        Change::Reject { code, .. } => {
            command.reject_before_dispatch(claim, *code, now.clone())?;
            lane.lease = None;
            revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?
        }
        Change::Claim { .. } | Change::Reconcile(_) => unreachable!(),
    };
    let agent = load_agent(store, &claim.agent_id, session).await?;
    if !fence_parent(store, agent.as_ref(), session).await? {
        return Err(CommandLedgerError::StaleClaim.into());
    }
    write(store, &command, revision, &lane, session).await?;
    Ok(Some(command))
}

pub(super) async fn load_claim(
    store: &MongoSandboxStore,
    claim: &CommandClaim,
    now: &str,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
    let (lane, row) = store
        .core()
        .read_claim_lane_and_command_in_session(&claim.agent_id, &claim.command_id, session)
        .await?
        .ok_or_else(|| {
            InterruptBindReject::LaneClaim.record();
            CommandLedgerError::StaleClaim
        })?;
    lane.require_claim(claim, now)
        .inspect_err(|_| InterruptBindReject::LaneClaim.record())?;
    let row = row.ok_or_else(|| {
        InterruptBindReject::CommandClaim.record();
        CommandLedgerError::StaleClaim
    })?;
    let command = records::read(&row)?;
    command
        .require_claim(claim, now)
        .inspect_err(|_| InterruptBindReject::CommandClaim.record())?;
    if lane.lease != command.work.lease {
        return Err(CommandLedgerError::Corrupt.into());
    }
    Ok((command, lane, row))
}

async fn claim_next(
    store: &MongoSandboxStore,
    request: &CommandClaimRequest,
    observed: Option<&(layer2_core::ids::AgentCommandId, u64)>,
    session: &mut ClientSession,
) -> Result<Option<AdmittedAgentCommand>, ApplyError> {
    let Some((mut lane, agent)) = store
        .core()
        .read_claim_lane_and_agent_in_session(&request.agent_id, session)
        .await?
    else {
        return Ok(None);
    };
    if lane
        .lease
        .as_ref()
        .is_some_and(|lease| lease.live_at(&request.now))
    {
        return Ok(None);
    }
    let agent = agent
        .as_ref()
        .map(read_agent)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt)?;
    let Some((mut command, _)) = select_next(
        store,
        &request.agent_id,
        agent.as_ref(),
        &request.now,
        session,
    )
    .await?
    else {
        return Ok(None);
    };
    let observed = observed.map(|(id, revision)| SelectedCommand {
        id: id.as_str(),
        revision: *revision,
    });
    let selected = SelectedCommand {
        id: command.receipt.envelope.command_id.as_str(),
        revision: command.revision,
    };
    if !turn_selection(observed, selected) {
        return Ok(None);
    }
    let revision = command.revision;
    if !lane.claim(&mut command, request)? {
        return Ok(None);
    }
    if !fence_parent(store, agent.as_ref(), session).await? {
        // An empty selection permits queued preparation in the worker.
        return Err(CommandLedgerError::StaleClaim.into());
    }
    write(store, &command, revision, &lane, session).await?;
    Ok(Some(command))
}

// formal: blocked — Read the queue on the caller's session, sample its clock, then sample again for the exact Interrupt. Execute turn_interrupt and turn_lane on the actual values and return the proved claim and row. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::admission_leaf_fence::inline_interrupt_keeps_the_selected_row_and_proposed_claim
pub(in crate::store) async fn claim_interrupt(
    store: &MongoSandboxStore,
    agent: &Agent,
    proposed: &CommandClaim,
    observed: &AdmittedAgentCommand,
    session: &mut ClientSession,
) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
    let (lane, ordered) = store
        .core()
        .read_interrupt_claim_queue_in_session(&agent.id, session)
        .await?;
    let (command, row) = select_ready(ordered, Some(agent), &layer2_core::now_rfc3339())
        .ok_or(CommandLedgerError::StaleClaim)?;
    claim_selected_interrupt(
        agent,
        proposed,
        observed,
        command,
        lane,
        row,
        &layer2_core::now_rfc3339(),
    )
}

// formal: blocked — Project the retained lane, request and selected command into turn_lane and apply the returned exact fields. Then apply turn_interrupt to the proposed claim. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::admission_leaf_fence::inline_interrupt_keeps_the_selected_row_and_proposed_claim
pub(in crate::store) fn claim_selected_interrupt(
    agent: &Agent,
    proposed: &CommandClaim,
    observed: &AdmittedAgentCommand,
    mut command: AdmittedAgentCommand,
    mut lane: CommandLane,
    row: Document,
    now: &str,
) -> Result<(AdmittedAgentCommand, CommandLane, Document), ApplyError> {
    let selected_id = command.receipt.envelope.command_id.clone();
    // formal: no decision — Borrow the exact four fields of the retained claim.
    fn identity(claim: &CommandClaim) -> TurnClaim<'_> {
        TurnClaim {
            agent: claim.agent_id.as_str(),
            command: claim.command_id.as_str(),
            holder: &claim.holder,
            fence: claim.fence,
        }
    }
    let facts = InterruptObservation {
        observed: SelectedCommand {
            id: observed.receipt.envelope.command_id.as_str(),
            revision: observed.revision,
        },
        selected: Some(SelectedCommand { id: selected_id.as_str(), revision: command.revision }),
        same_record: command == *observed,
        interrupt: matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
        proposed: identity(proposed),
        agent: agent.id.as_str(),
        now: layer2_core::seconds_from_rfc3339(now),
        deadline: layer2_core::seconds_from_rfc3339(&command.queue_deadline),
        deadline_text: &observed.queue_deadline,
    };
    let request = match turn_interrupt::<(), CommandLedgerError>(facts, InterruptLane::Untried) {
        InterruptStep::Claim { agent, holder, deadline } => CommandClaimRequest {
            agent_id: AgentId(agent.to_owned()),
            holder: holder.to_owned(),
            now: now.to_owned(),
            expires_at: deadline.to_owned(),
        },
        _ => return Err(CommandLedgerError::StaleClaim.into()),
    };
    let action = turn_lane(TurnLaneFacts {
        agent: request.agent_id.as_str(),
        command: selected_id.as_str(),
        holder: &request.holder,
        expiry: &request.expires_at,
        now: facts.now,
        expires_at: layer2_core::seconds_from_rfc3339(&request.expires_at),
        valid_holder: !request.holder.trim().is_empty()
            && request.holder.len() <= 256
            && !request.holder.chars().any(char::is_control),
        last_order: lane.last_order,
        order: command.receipt.agent_order,
        lane_live: lane.lease.as_ref().is_some_and(|lease| lease.live_at(now)),
        next_fence: lane.next_fence,
        queued: command.status == AgentResponseStatus::Queued,
        expired: command.queue_expired(now),
        deferred: !command.continuation_retry_delay(now).is_zero(),
        dispatched: command.work.dispatch.is_some(),
        same_agent: command.receipt.envelope.agent_id == request.agent_id,
        command_live: command.work.lease.as_ref().is_some_and(|lease| lease.live_at(now)),
        revision: command.revision,
    });
    let outcome = match action {
        TurnLaneAction::Invalid => InterruptLane::Failed(CommandLedgerError::Invalid),
        TurnLaneAction::Corrupt => InterruptLane::Failed(CommandLedgerError::Corrupt),
        TurnLaneAction::Busy => InterruptLane::Busy,
        TurnLaneAction::Conflict => InterruptLane::Failed(CommandLedgerError::Conflict),
        TurnLaneAction::Write { agent, command: id, holder, expiry, fence, following_fence, revision } => {
            let actual = TurnClaim { agent, command: id, holder, fence };
            let lease = CommandLease {
                claim: CommandClaim {
                    agent_id: request.agent_id.clone(),
                    command_id: selected_id.clone(),
                    holder: actual.holder.to_owned(),
                    fence: actual.fence,
                },
                expires_at: expiry.to_owned(),
            };
            let live = lease.live_at(now);
            command.revision = revision;
            command.work.lease = Some(lease.clone());
            lane.lease = Some(lease);
            lane.next_fence = following_fence;
            InterruptLane::Claimed {
                actual: Some(actual),
                live,
                result: (command, lane, row),
            }
        }
    };
    match turn_interrupt(facts, outcome) {
        InterruptStep::Granted(result) => Ok(result),
        InterruptStep::Failed(error) => Err(error.into()),
        _ => Err(CommandLedgerError::StaleClaim.into()),
    }
}

async fn select_next(
    store: &MongoSandboxStore,
    agent_id: &AgentId,
    agent: Option<&Agent>,
    now: &str,
    session: &mut ClientSession,
) -> Result<Option<(AdmittedAgentCommand, Document)>, ApplyError> {
    let ordered = store
        .core()
        .read_claim_candidates_in_session(agent_id, session)
        .await?;
    Ok(select_ready(ordered, agent, now))
}

// formal: blocked — Sort the ledger snapshot stably by queue priority. Preserve the BSON row at the index chosen by turn_queue. | store::sandbox_mongo_integration_tests::transaction_reconciliation_tests::admission_leaf_fence::inline_interrupt_keeps_the_selected_row_and_proposed_claim
pub(in crate::store) fn select_ready(
    ordered: Vec<(AdmittedAgentCommand, Document)>,
    agent: Option<&Agent>,
    now: &str,
) -> Option<(AdmittedAgentCommand, Document)> {
    let mut entries: Vec<_> = ordered
        .into_iter()
        .map(|(command, row)| {
            let envelope = &command.receipt.envelope;
            let facts = TurnQueueFacts {
                order: command.receipt.agent_order,
                replacement: matches!(envelope.command, AgentCommand::Message {
                    order: AgentInputOrder::InterruptAfterTurn { .. }, ..
                }),
                message: matches!(envelope.command, AgentCommand::Message { .. }),
                onboarding: envelope.source.kind == AgentSourceKind::Onboarding,
                queued: command.status == AgentResponseStatus::Queued,
                waiting_channel: command.status == AgentResponseStatus::WaitingAction
                    && matches!(envelope.actor, AgentActor::Channel { .. }),
                dispatched: command.work.dispatch.is_some(),
                live_lease: command.work.lease.as_ref().is_some_and(|lease| lease.live_at(now)),
                expired: command.queue_expired(now),
                deferred: !command.continuation_retry_delay(now).is_zero(),
                agent: agent.map(|agent| TurnQueueAgent {
                    restart_order: agent.work.pre_restart_command_order,
                    live: agent.status.is_live(),
                    stopping: agent.requested_stop_reason.is_some(),
                    operation_blocks: agent.conversation.operation.as_ref()
                        .is_some_and(|operation| operation.blocks_dispatch()),
                    timeout_blocks: agent.conversation.turn_timeout.as_ref()
                        .is_some_and(|timeout| timeout.blocks_dispatch()),
                    ready: agent.status == AgentStatus::Ready,
                    work_settled: agent.work.is_settled(),
                    active_turn: agent.conversation.active_turn.is_some(),
                    prior_messages_delivered: agent.conversation.queued_messages.iter()
                        .all(|message| message.state == QueuedMessageState::Delivered),
                    first_message_allows: agent.conversation.first_message.as_ref()
                        .is_none_or(|first| first.is_terminal() || is_bound_trigger_first(&command, agent)),
                }),
            };
            let (priority, eligibility) = turn_queue_entry(facts);
            (priority, eligibility, (command, row))
        })
        .collect();
    entries.sort_by_key(|(priority, _, _)| *priority);
    let queue: Vec<_> = entries.iter().map(|(_, eligibility, _)| *eligibility).collect();
    let index = turn_queue(&queue)?;
    Some(entries.swap_remove(index).2)
}


pub(super) async fn load_agent(
    store: &MongoSandboxStore,
    id: &AgentId,
    session: &mut ClientSession,
) -> Result<Option<Agent>, ApplyError> {
    store
        .agents
        .find_one(doc! { "_id": id.as_str() })
        .session(session)
        .await?
        .as_ref()
        .map(read_agent)
        .transpose()
        .map_err(|_| CommandLedgerError::Corrupt.into())
}

pub(super) async fn fence_parent(
    store: &MongoSandboxStore,
    agent: Option<&Agent>,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    // An orphan command remains claimable for terminal refusal.
    let Some(agent) = agent else { return Ok(true) };
    if write_parent_fence(store, agent, session).await? {
        return Ok(true);
    }
    Ok(store
        .sandboxes
        .find_one(doc! { "_id": agent.sandbox_id.as_str() })
        .projection(doc! { "_id": 1 })
        .session(session)
        .await?
        .is_none())
}

pub(super) async fn write_parent_fence(
    store: &MongoSandboxStore,
    agent: &Agent,
    session: &mut ClientSession,
) -> Result<bool, ApplyError> {
    let updated = crate::store::work_lease_update::with_fence(
        &store.sandboxes,
        doc! {
            "_id": agent.sandbox_id.as_str(),
            "document_schema_version": crate::store::work_schema::versions(),
            "owner": agent.owner.as_str(),
            "record.owner": agent.owner.as_str(),
        },
        None,
        "agent_command_worker_fence",
        session,
    )
    .await?;
    Ok(updated.matched_count == 1)
}

/// The pending Stop has a dispatch, so it cannot release an unexecuted budget.
/// A matched-count failure must abort the whole transaction, including the audit.
pub(in crate::store) async fn write_interrupt(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    lane: &CommandLane,
    audit: &CommandAuthorizationAudit,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    let models = vec![
        store
            .core()
            .command_row_update(command, expected_revision)?
            .into(),
        store.core().command_lane_update(command, lane)?.into(),
        InsertOneModel::builder()
            .namespace(store.command_authorization_audits.namespace())
            .document(super::audit::document(audit)?)
            .build()
            .into(),
    ];
    let Some(result) = super::reserve::try_ordered_writes(store, models, session).await? else {
        write(store, command, expected_revision, lane, session).await?;
        return super::audit::append(store, audit, session).await;
    };
    for index in [0, 1] {
        if !result
            .update_results
            .get(&index)
            .is_some_and(|r| r.matched_count == 1)
        {
            return Err(CommandLedgerError::Conflict.into());
        }
    }
    if !result.insert_results.contains_key(&2) {
        return Err(CommandLedgerError::Corrupt.into());
    }
    Ok(())
}

pub(in crate::store) async fn write(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    lane: &CommandLane,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    write_command(store, command, expected_revision, session).await?;
    store
        .core()
        .write_command_lane_in_session(command, lane, session)
        .await
}

pub(super) async fn write_command(
    store: &MongoSandboxStore,
    command: &AdmittedAgentCommand,
    expected_revision: u64,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    super::super::budget::release_unexecuted(store, command, session)
        .await
        .map_err(|error| match error {
            super::super::agent_conversation_store::ApplyError::Driver(error) => {
                ApplyError::Driver(error)
            }
            _ => ApplyError::Domain(CommandLedgerError::Unavailable),
        })?;
    store
        .core()
        .write_command_row_in_session(command, expected_revision, session)
        .await
}
