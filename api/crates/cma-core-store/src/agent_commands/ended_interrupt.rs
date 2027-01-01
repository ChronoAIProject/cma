//! Retire an expired Interrupt after its target turn ended, on the caller's transaction.

use std::future::Future;

use layer2_core::{
    ids::{AgentId, SandboxId},
    sandbox::{
        agent_io::{
            AdmittedAgentCommand, AgentActor, AgentAuthorizationRevision, AgentCommand,
            AgentCommandSource, AgentOwner, AgentResponseStatus, CommandAuthorizationAudit,
            CommandAuthorizationEffect, CommandDispatch, CommandEvidence, CommandFailure,
            CommandFailureCode, CommandLane, CommandLedgerError, TargetedControlBinding,
        },
        store::AgentConversationMutation,
        Agent, AgentLogKind, AgentOperationKind,
    },
};
use mongodb::{
    bson::{doc, Document},
    ClientSession, Collection,
};

use super::{lane_records, reconciliation_park, records, ApplyError};

#[doc(hidden)]
pub mod rules;

use rules::{
    accepts_proposal, audit_matches, keeps_lease, retirement, retires_command, sole_row,
    stop_target, target_ended, DispatchAuthority, DispatchPosition, Proposal, ResponseState,
    RowRefusal, StopCommand, StopTarget, TurnEnd,
};

/// The caller's collection handles for the rows read by a retirement.
pub struct Collections<'a> {
    pub commands: &'a Collection<Document>,
    pub audits: &'a Collection<Document>,
    pub agents: &'a Collection<Document>,
    pub lanes: &'a Collection<Document>,
}

/// Application evidence and writes that share the caller's transaction.
pub trait EndedInterruptEffects: Sync {
    fn read_audit(&self, row: &Document) -> Result<CommandAuthorizationAudit, CommandLedgerError>;

    fn evidence<'a>(
        &'a self,
        agent: &'a Agent,
        row: &'a Document,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<CommandEvidence, ApplyError>> + Send + 'a;

    fn checked_cancel<'a>(
        &'a self,
        row: &'a Document,
        command: &'a AdmittedAgentCommand,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<Option<TargetedControlBinding>, ApplyError>> + Send + 'a;

    fn retained_target(
        &self,
        row: &Document,
    ) -> Result<Option<TargetedControlBinding>, CommandLedgerError>;

    fn fence_parent<'a>(
        &'a self,
        agent: &'a Agent,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<bool, ApplyError>> + Send + 'a;

    fn write<'a>(
        &'a self,
        command: &'a AdmittedAgentCommand,
        expected_revision: u64,
        lane: &'a CommandLane,
        session: &'a mut ClientSession,
    ) -> impl Future<Output = Result<(), ApplyError>> + Send + 'a;
}

/// One identity of a dispatch audit. Values of different identities never compare equal.
#[derive(PartialEq)]
enum AuthorityValue<'a> {
    Dispatch(&'a CommandDispatch),
    Agent(&'a AgentId),
    Owner(&'a AgentOwner),
    Actor(&'a AgentActor),
    Source(&'a AgentCommandSource),
    Credential(&'a AgentAuthorizationRevision),
    Kind(AgentOperationKind),
    Sandbox(&'a SandboxId),
}

// formal: no decision — Project the stored audit fields under their own identities.
fn audited_authority(audit: &CommandAuthorizationAudit) -> DispatchAuthority<AuthorityValue<'_>> {
    DispatchAuthority {
        dispatch: match &audit.effect {
            CommandAuthorizationEffect::Dispatch { dispatch } => {
                Some(AuthorityValue::Dispatch(dispatch))
            }
            _ => None,
        },
        agent: AuthorityValue::Agent(&audit.agent_id),
        owner: AuthorityValue::Owner(&audit.owner),
        actor: AuthorityValue::Actor(&audit.actor),
        source: AuthorityValue::Source(&audit.source),
        credential: AuthorityValue::Credential(&audit.credential_authority),
        kind: AuthorityValue::Kind(audit.command_kind),
        sandbox: audit
            .resources
            .first()
            .map(|resource| AuthorityValue::Sandbox(&resource.sandbox_id)),
        revision: audit.command_revision,
    }
}

// formal: no decision — Project the command, Agent and operation fields that its dispatch audit recorded.
fn command_authority<'a>(
    command: &'a AdmittedAgentCommand,
    dispatch: &'a CommandDispatch,
    agent: &'a Agent,
    kind: AgentOperationKind,
) -> DispatchAuthority<AuthorityValue<'a>> {
    let envelope = &command.receipt.envelope;
    DispatchAuthority {
        dispatch: Some(AuthorityValue::Dispatch(dispatch)),
        agent: AuthorityValue::Agent(&agent.id),
        owner: AuthorityValue::Owner(&envelope.owner),
        actor: AuthorityValue::Actor(&envelope.actor),
        source: AuthorityValue::Source(&envelope.source),
        credential: AuthorityValue::Credential(&envelope.authorization),
        kind: AuthorityValue::Kind(kind),
        sandbox: Some(AuthorityValue::Sandbox(&agent.sandbox_id)),
        revision: command.revision,
    }
}

// formal: no decision — Copy each stored response status to the state with the same name.
fn response_state(status: AgentResponseStatus) -> ResponseState {
    match status {
        AgentResponseStatus::Queued => ResponseState::Queued,
        AgentResponseStatus::InProgress => ResponseState::InProgress,
        AgentResponseStatus::WaitingAction => ResponseState::WaitingAction,
        AgentResponseStatus::Completed => ResponseState::Completed,
        AgentResponseStatus::Failed => ResponseState::Failed,
        AgentResponseStatus::Cancelled => ResponseState::Cancelled,
    }
}

/// Called by the normal conversation writer after it has fenced the current
/// owner. Only the exact expired Stop and the corresponding Agent operation
/// may change. Its response and budget retain their own terminal evidence.
// formal: core — Settle only the exact expired Stop of an ended turn, with its guarded dispatch audit and target. | MongoDB driver and persisted record codecs | Read each original row on the supplied session, apply its rule before the next read and keep the first refusal, then fence the parent and write the planned settlement. Also decided by agent_commands::ended_interrupt::rules::accepts_proposal, agent_commands::ended_interrupt::rules::sole_row, agent_commands::ended_interrupt::rules::retires_command, agent_commands::ended_interrupt::rules::audit_matches, agent_commands::ended_interrupt::rules::stop_target, agent_commands::ended_interrupt::rules::target_ended, agent_commands::ended_interrupt::rules::keeps_lease. | agent_commands::ended_interrupt::rules::retirement
pub async fn retire(
    rows: Collections<'_>,
    effects: &impl EndedInterruptEffects,
    owned: bool,
    agent: &Agent,
    latest_turn: Option<u64>,
    mutation: &AgentConversationMutation,
    session: &mut ClientSession,
) -> Result<(), ApplyError> {
    use CommandLedgerError::{Conflict, Corrupt};
    let expected = AgentConversationMutation::ended_interrupt(agent, mutation.appended_at.clone())
        .ok_or(Conflict)?;
    let operation = agent.conversation.operation.as_ref().ok_or(Conflict)?;
    if !accepts_proposal(
        owned,
        latest_turn,
        operation.turn_sequence,
        Proposal {
            agent: &mutation.agent,
            logs: &mutation.agent_logs,
        },
        Proposal {
            agent: &expected.agent,
            logs: &expected.agent_logs,
        },
        PartialEq::eq,
        PartialEq::eq,
    ) {
        return Err(Conflict.into());
    }
    let mut matching = rows
        .commands
        .find(doc! {
            "agent_id": agent.id.as_str(),
            "record.work.dispatch.operation_sequence": i64::try_from(operation.sequence)
                .map_err(|_| Corrupt)?,
        })
        .limit(2)
        .session(&mut *session)
        .await?;
    let first = matching.next(&mut *session).await.transpose()?;
    let second = if first.is_some() {
        matching.next(&mut *session).await.transpose()?
    } else {
        None
    };
    let row = sole_row(first, second).map_err(|refusal| match refusal {
        RowRefusal::Conflict => Conflict,
        RowRefusal::Corrupt => Corrupt,
    })?;
    let mut command = records::read(&row)?;
    let dispatch = command.work.dispatch.as_ref().ok_or(Conflict)?;
    if !retires_command(
        StopCommand {
            interrupt: matches!(command.receipt.envelope.command, AgentCommand::Interrupt),
            person: match &command.receipt.envelope.owner {
                AgentOwner::Person { subject } => Some(subject.as_str()),
                AgentOwner::Organization { .. } => None,
            },
            event_cursor: command.receipt.event_cursor,
            blocked: reconciliation_park::blocked(&row),
            recheck: reconciliation_park::stop_response_recheck(&row),
        },
        agent.owner.as_str(),
        operation.turn_sequence,
        operation.sequence,
    ) {
        return Err(Conflict.into());
    }
    // Only guarded dispatches check the active turn inside the ordered writer.
    // A prior epoch's queued frames are also refused by the runtime writer.
    let audit = rows
        .audits
        .find_one(doc! {
            "command_id": dispatch.claim.command_id.as_str(),
            "record.effect.kind": "dispatch",
        })
        .session(&mut *session)
        .await?
        .ok_or(Conflict)?;
    let audit = effects.read_audit(&audit)?;
    if !audit_matches(
        &audited_authority(&audit),
        &command_authority(&command, dispatch, agent, operation.intent.kind()),
        PartialEq::eq,
    ) {
        return Err(Conflict.into());
    }
    let agent_row = rows
        .agents
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(Conflict)?;
    let evidence = effects
        .evidence(agent, &agent_row, &command, session)
        .await?;
    let terminal = evidence
        .verified_ended_interrupt(&command, agent, &layer2_core::now_rfc3339())
        .ok_or(Conflict)?;
    let guarded = effects.checked_cancel(&row, &command, session).await?;
    let retained = if guarded.is_none() {
        effects.retained_target(&row)?
    } else {
        None
    };
    match stop_target(guarded, retained) {
        StopTarget::Untargeted => {}
        // Historical targeted controls lack the guarded cancellation receipt.
        StopTarget::Unproven => return Err(Conflict.into()),
        StopTarget::Guarded(binding) => {
            let source = rows
                .commands
                .find_one(doc! { "_id": binding.response_command_id.as_str() })
                .session(&mut *session)
                .await?
                .ok_or(Conflict)?;
            let response = records::read(&source)?;
            binding.validate_response(&command, &response)?;
            if !target_ended(
                &binding.agent_created_at,
                &agent.created_at,
                match terminal.kind {
                    AgentLogKind::TurnCompleted { .. } => TurnEnd::Completed,
                    AgentLogKind::TurnFailed { .. } => TurnEnd::Failed,
                    _ => TurnEnd::Other,
                },
                response_state(response.status),
                response
                    .work
                    .dispatch
                    .as_ref()
                    .map(|dispatch| DispatchPosition {
                        generation: dispatch.runtime_generation,
                        sequence: dispatch.operation_sequence,
                    }),
                DispatchPosition {
                    generation: operation.runtime_generation,
                    sequence: operation.sequence,
                },
            ) {
                return Err(Conflict.into());
            }
        }
    }
    let lane = rows
        .lanes
        .find_one(doc! { "_id": agent.id.as_str() })
        .session(&mut *session)
        .await?
        .ok_or(Conflict)?;
    let mut lane = lane_records::read(&lane, agent.id.as_str())?;
    if !keeps_lease(
        lane.lease.as_ref(),
        command.work.lease.as_ref(),
        PartialEq::eq,
    ) {
        return Err(Conflict.into());
    }
    if !effects.fence_parent(agent, session).await? {
        return Err(Conflict.into());
    }
    let settled = retirement(command.revision, terminal.appended_at.clone()).ok_or(Corrupt)?;
    command.revision = settled.revision;
    command.status = AgentResponseStatus::Failed;
    command.work.failure = Some(CommandFailure {
        code: CommandFailureCode::TargetTurnChanged,
        at: settled.failed_at,
    });
    command.work.lease = settled.command_lease;
    lane.lease = settled.lane_lease;
    effects
        .write(&command, settled.expected_revision, &lane, session)
        .await
}
