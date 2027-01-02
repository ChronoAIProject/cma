use super::*;
use crate::store::agent_commands::audit;
use layer2_core::sandbox::{
    agent_io::{
        AgentCommand, AgentOwner, CommandAuthorizationEffect, CommandFailure, CommandFailureCode,
    },
    store::AgentConversationMutation,
    Agent, AgentLogKind,
};

/// Called by the normal conversation writer after it has fenced the current
/// owner. Only the exact expired Stop and the corresponding Agent operation
/// may change. Its response and budget retain their own terminal evidence.
pub(in crate::store::agent_commands) async fn retire_ended_interrupt(
    store: &MongoSandboxStore,
    agent: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use CommandLedgerError::Conflict;
    let expected = AgentConversationMutation::ended_interrupt(agent, mutation.appended_at.clone())
        .ok_or(Conflict)?;
    let operation = agent.conversation.operation.as_ref().ok_or(Conflict)?;
    if store.agent_ownership.is_none()
        || latest_turn != Some(operation.turn_sequence)
        || mutation.agent != expected.agent
        || mutation.agent_logs != expected.agent_logs
    {
        return Err(Conflict.into());
    }
    let mut rows = store
        .agent_commands
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "record.work.dispatch.operation_sequence": i64::try_from(operation.sequence)
                .map_err(|_| CommandLedgerError::Corrupt)?,
        })
        .limit(2)
        .session(&mut *session)
        .await?;
    let row = rows
        .next(&mut *session)
        .await
        .transpose()?
        .ok_or(Conflict)?;
    if rows.next(&mut *session).await.transpose()?.is_some() {
        return Err(CommandLedgerError::Corrupt.into());
    }
    let mut command = records::read(&row)?;
    let dispatch = command.work.dispatch.as_ref().ok_or(Conflict)?;
    if command.receipt.envelope.command != AgentCommand::Interrupt
        || command.receipt.envelope.owner
            != (AgentOwner::Person {
                subject: agent.owner.clone(),
            })
        || command.receipt.event_cursor < operation.turn_sequence
        || command.receipt.event_cursor >= operation.sequence
        || (reconcile_park::blocked(&row)
            && !matches!(
                reconcile_park::stop_response_recheck(&row),
                Some(Reason::StopResponseTurnChanged)
            ))
    {
        return Err(Conflict.into());
    }
    // Only guarded dispatches check the active turn inside the ordered writer.
    // A prior epoch's queued frames are also refused by the runtime writer.
    if let Some(credit) = targeted_control::retained_credit_stop(&row, &command)? {
        // The credit-only marker binds this dispatch to the reservation on
        // the original write session. The native writer rechecks it again.
        if credit.target.sandbox != agent.sandbox_id || credit.payer != agent.owner {
            return Err(Conflict.into());
        }
    } else {
        let audit = store
            .command_authorization_audits
            .find_one(doc! {
                "command_id": dispatch.claim.command_id.as_str(),
                "record.effect.kind": "dispatch",
            })
            .session(&mut *session)
            .await?
            .ok_or(Conflict)?;
        let audit = audit::read(&audit)?;
        if audit.effect
            != (CommandAuthorizationEffect::Dispatch {
                dispatch: dispatch.clone(),
            })
            || audit.agent_id != agent.id
            || audit.owner != command.receipt.envelope.owner
            || audit.actor != command.receipt.envelope.actor
            || audit.source != command.receipt.envelope.source
            || audit.credential_authority != command.receipt.envelope.authorization
            || audit.command_revision > command.revision
            || audit.command_kind != operation.intent.kind()
            || audit.resources[0].sandbox_id != agent.sandbox_id
        {
            return Err(Conflict.into());
        }
    }
    let agent_row = store
        .agents
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(Conflict)?;
    let (evidence, _) = load_evidence(store, agent, &agent_row, &command, None, session)
        .await
        .map_err(|error| match error {
            EvidenceError::Apply(error) => error,
            _ => CommandLedgerError::Corrupt.into(),
        })?;
    let terminal = evidence
        .verified_ended_interrupt(&command, agent, &layer2_core::now_rfc3339())?
        .ok_or(Conflict)?;
    if let Some((binding, _)) =
        targeted_control::checked_cancel(store, &row, &command, Some(&mut *session)).await?
    {
        let source = store
            .agent_commands
            .find_one(doc! {"_id": binding.response_command_id.as_str()})
            .session(&mut *session)
            .await?
            .ok_or(Conflict)?;
        let response = records::read(&source)?;
        binding.validate_claimed_response(&command, &response)?;
        let expected_status = match terminal.kind {
            AgentLogKind::TurnCompleted { .. } => AgentResponseStatus::Completed,
            AgentLogKind::TurnFailed { .. } => AgentResponseStatus::Failed,
            _ => return Err(Conflict.into()),
        };
        if binding.agent_created_at != agent.created_at
            || (response.status.is_terminal() && response.status != expected_status)
            || response.work.dispatch.as_ref().is_none_or(|d| {
                d.runtime_generation != operation.runtime_generation
                    || d.operation_sequence >= operation.sequence
            })
        {
            return Err(Conflict.into());
        }
    } else if targeted_control::binding(&row)?.is_some() {
        // Historical targeted controls lack the guarded cancellation receipt.
        return Err(Conflict.into());
    }
    let lane = store
        .agent_command_orders
        .find_one(doc! {"_id": agent.id.as_str()})
        .session(&mut *session)
        .await?
        .ok_or(Conflict)?;
    let mut lane = lane_records::read(&lane, agent.id.as_str())?;
    if lane.lease != command.work.lease
        || !worker_apply::write_parent_fence(store, agent, session).await?
    {
        return Err(Conflict.into());
    }
    let revision = command.revision;
    command.revision = revision.checked_add(1).ok_or(CommandLedgerError::Corrupt)?;
    command.status = AgentResponseStatus::Failed;
    command.work.failure = Some(CommandFailure {
        code: CommandFailureCode::TargetTurnChanged,
        at: terminal.appended_at.clone(),
    });
    command.work.lease = None;
    lane.lease = None;
    worker_apply::write(store, &command, revision, &lane, session).await
}
