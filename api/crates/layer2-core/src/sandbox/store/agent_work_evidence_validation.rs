use crate::sandbox::event::AgentPreparationStage;
use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentEffect, AgentLogKind, AgentStatus, SandboxEventKind, Worktree};
use layer3_adapter::{AgentCloseRequest, AgentProcessAction, AgentSlot};

use super::agent_work_transition_validation::PublicationKind;
use super::agent_work_validation::stamp;
use super::{AgentWorkMutation, SandboxStoreError};

pub const MAX_AGENT_WORK_RECEIPTS: usize = 16;
pub const MAX_AGENT_CLEANUP_DEBT: usize = 8;
const MAX_OPERATION_ID_BYTES: usize = 256;

/// Verify immutable evidence still retained by the aggregate.
pub(super) fn validate_histories(
    current: &Agent,
    next: &Agent,
    appended_at: &str,
) -> Result<(), SandboxStoreError> {
    let ceiling = stamp(appended_at)?;
    for agent in [current, next] {
        if agent.work.cleanup_debt.len() > MAX_AGENT_CLEANUP_DEBT
            || agent.work.receipts.len() > MAX_AGENT_WORK_RECEIPTS
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut previous = None;
        let mut previous_open = None;
        for receipt in &agent.work.receipts {
            let rank = effect_rank(receipt.effect);
            let completed = stamp(&receipt.completed_at)?;
            if completed > ceiling
                || previous.is_some_and(|(prior_rank, prior_time)| {
                    prior_rank >= rank || prior_time > completed
                })
                || !valid_retained_effect(
                    agent,
                    receipt.effect,
                    &receipt.operation_id,
                    &receipt.request_sha256,
                )
            {
                return Err(SandboxStoreError::Conflict);
            }
            if receipt.effect == AgentEffect::OpenConversation {
                previous_open =
                    AgentProcessAction::Open.incarnation(agent.id.as_str(), &receipt.operation_id);
            }
            if receipt.effect == AgentEffect::CloseProcess
                && !valid_sha256(&receipt.operation_id)
                && previous_open.is_some_and(|incarnation| {
                    AgentProcessAction::Close.incarnation(agent.id.as_str(), &receipt.operation_id)
                        != Some(incarnation)
                })
            {
                return Err(SandboxStoreError::Conflict);
            }
            previous = Some((rank, completed));
        }
        if let Some(open) = &agent.work.original_open {
            if stamp(&open.completed_at)? > ceiling
                || agent
                    .conversation
                    .conversation_id
                    .as_deref()
                    .is_none_or(|id| !open.matches(&agent.id, id))
            {
                return Err(SandboxStoreError::Conflict);
            }
        }
        let mut previous = None;
        for debt in &agent.work.cleanup_debt {
            let rank = effect_rank(debt.effect);
            if !debt.is_retirement_local()
                || previous.is_some_and(|prior| prior >= rank)
                || !valid_retained_effect(
                    agent,
                    debt.effect,
                    &debt.operation_id,
                    &debt.request_sha256,
                )
                || agent
                    .work
                    .receipts
                    .iter()
                    .any(|receipt| receipt.effect == debt.effect)
                || agent
                    .work
                    .original_open
                    .as_ref()
                    .is_some_and(|open| open.operation_id == debt.operation_id)
            {
                return Err(SandboxStoreError::Conflict);
            }
            previous = Some(rank);
        }
    }
    Ok(())
}

pub(super) fn open_intent_matches(agent: &Agent) -> bool {
    agent.operation_lease().is_some_and(|lease| {
        lease.op_kind == MajorOpKind::StartAgent
            && lease.phase == OpExecPhase::Executing
            && agent.work.cleanup_debt.iter().any(|debt| {
                debt.is_open()
                    && debt.operation_id
                        == lease
                            .effect_keys(agent.id.as_str())
                            .supervisor_operation_key("open_agent_complete")
                            .as_str()
                    && valid_sha256(&debt.request_sha256)
            })
    })
}

fn effect_rank(effect: AgentEffect) -> u8 {
    match effect {
        AgentEffect::AddWorktree => 0,
        AgentEffect::MaterializeHome => 1,
        AgentEffect::OpenConversation => 2,
        AgentEffect::CloseProcess => 3,
        AgentEffect::RemoveHome => 4,
        AgentEffect::RemoveWorktree => 5,
    }
}

fn valid_retained_effect(
    agent: &Agent,
    effect: AgentEffect,
    operation_id: &str,
    digest: &str,
) -> bool {
    if operation_id.trim().is_empty()
        || operation_id.len() > MAX_OPERATION_ID_BYTES
        || !valid_sha256(digest)
    {
        return false;
    }
    // Guarded v4 publications independently prove the exact effect key before
    // the first write. Historical physical receipts retain their original identity.
    if valid_sha256(operation_id) {
        return true;
    }
    match effect {
        AgentEffect::MaterializeHome => {
            operation_id == format!("agent:{}:home:create:v1", agent.id)
        }
        AgentEffect::OpenConversation => AgentProcessAction::Open
            .incarnation(agent.id.as_str(), operation_id)
            .is_some(),
        AgentEffect::CloseProcess => {
            match AgentProcessAction::Close.incarnation(agent.id.as_str(), operation_id) {
                Some(1) => true,
                Some(_) => {
                    AgentCloseRequest::new(operation_id, AgentSlot::new(agent.id.as_str()))
                        .request_sha256
                        == digest
                }
                None => false,
            }
        }
        AgentEffect::RemoveHome => operation_id == format!("agent:{}:home:remove:v1", agent.id),
        AgentEffect::AddWorktree | AgentEffect::RemoveWorktree => true,
    }
}

fn valid_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(super) fn validate_evidence(
    current: &Agent,
    _worktree: &Worktree,
    mutation: &AgentWorkMutation,
    kind: PublicationKind,
) -> Result<(), SandboxStoreError> {
    let next = &mutation.agent;
    let logs_match = match kind {
        PublicationKind::Intent | PublicationKind::WorkspaceBound => mutation.agent_logs.is_empty(),
        PublicationKind::StartupNotice => matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::SignInRequired { url, code, message }]
                if !url.is_empty() && valid_notice_text(url, 4096)
                    && code.as_ref().is_none_or(|value| valid_notice_text(value, 512))
                    && message.as_ref().is_none_or(|value| valid_notice_text(value, 4096))
        ),
        PublicationKind::Retry => {
            // Stores separately prove the retained marker in the same snapshot
            // before accepting an empty cleanup retry publication.
            super::agent_cleanup_capacity_retry(current, mutation)
                || (current.has_no_runtime_effects() && mutation.agent_logs.is_empty())
                || (current.status == AgentStatus::Starting
                    && matches!(
                        mutation.agent_logs.as_slice(),
                        [AgentLogKind::InitialPreparationFailed { stage, .. }]
                            if preparation_stage_applicable(current, *stage)
                    ))
        }
        PublicationKind::Advance => mutation.agent_logs.is_empty(),
        PublicationKind::Ready => matches!(
            mutation.agent_logs.as_slice(),
            [
                AgentLogKind::ConversationOpened { conversation_id, runtime_generation },
                AgentLogKind::StatusChanged { from: AgentStatus::Starting, to: AgentStatus::Ready }
            ] if Some(conversation_id) == next.conversation.conversation_id.as_ref()
                && Some(*runtime_generation) == next.conversation.runtime_generation
        ),
        PublicationKind::StartupFailure => matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::InitialPreparationFailed { stage, failure }]
                if preparation_stage_applicable(current, *stage)
                    && Some(failure) == next.failure.as_ref()
        ),
        PublicationKind::Stop => matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::Stopped { reason }]
                | [AgentLogKind::TurnInterrupted { .. }, AgentLogKind::Stopped { reason }]
                | [
                    AgentLogKind::TurnInterrupted { .. },
                    AgentLogKind::FirstMessageChanged { state: crate::sandbox::FirstMessageDelivery::Failed, .. },
                    AgentLogKind::Stopped { reason },
                ]
                if next.stop_reason.as_ref().is_some_and(|stop| stop.as_str() == reason)
        ),
        PublicationKind::Delete => {
            matches!(mutation.agent_logs.as_slice(), [AgentLogKind::Deleted])
        }
    };
    let event_matches = match kind {
        PublicationKind::Ready | PublicationKind::StartupFailure | PublicationKind::Stop => {
            matches!(
                mutation.sandbox_event.as_ref(),
                Some(SandboxEventKind::AgentStatusChanged { agent_id, from, to })
                    if agent_id == &next.id && *from == current.status && *to == next.status
            )
        }
        PublicationKind::Delete => matches!(
            mutation.sandbox_event.as_ref(),
            Some(SandboxEventKind::AgentDeleted { agent_id }) if agent_id == &next.id
        ),
        _ => mutation.sandbox_event.is_none(),
    };
    if logs_match && event_matches {
        Ok(())
    } else {
        Err(SandboxStoreError::Conflict)
    }
}

pub(super) fn preparation_stage_applicable(agent: &Agent, stage: AgentPreparationStage) -> bool {
    if agent.status != AgentStatus::Starting {
        return false;
    }
    match stage {
        AgentPreparationStage::WaitForWorkspace => agent.has_no_runtime_effects(),
        AgentPreparationStage::OpenConversation => open_intent_matches(agent),
        AgentPreparationStage::PublishReady => agent.work.original_open.is_some(),
        AgentPreparationStage::InstallSkill => {
            agent
                .work
                .resolved_skills
                .as_ref()
                .is_some_and(|skills| !skills.is_empty())
                && agent.work.original_open.is_none()
                && !open_intent_matches(agent)
        }
        AgentPreparationStage::AddWorktree => {
            agent.work.original_open.is_none()
                && !agent
                    .work
                    .receipts
                    .iter()
                    .any(|receipt| receipt.effect == AgentEffect::AddWorktree)
                && !open_intent_matches(agent)
        }
        AgentPreparationStage::MaterializeHome => {
            agent.work.original_open.is_none()
                && !agent
                    .work
                    .receipts
                    .iter()
                    .any(|receipt| receipt.effect == AgentEffect::MaterializeHome)
                && !open_intent_matches(agent)
        }
    }
}

fn valid_notice_text(value: &str, limit: usize) -> bool {
    value.len() <= limit
        && !value
            .chars()
            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\t'))
}
