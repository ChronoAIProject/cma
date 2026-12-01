//! Evidence-gated access to the agent log's terminal reserves.

use layer2_core::sandbox::store::{
    agent_cleanup_capacity_retry, AgentWorkMutation, AGENT_LOG_CAPACITY_FAILURE,
};
use layer2_core::sandbox::{
    lifecycle::{MajorOpKind, OpExecPhase},
    Agent, AgentEffect, AgentLogKind, AgentPreparationStage, AgentStatus, FirstMessageDelivery,
    SandboxEventKind, TypedFailure,
};

use super::agent_log_integrity::AppendCapacity;

pub(super) fn publication_capacity(
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> AppendCapacity {
    // The transaction proves that a cleanup marker has not already been
    // appended at this step. Subsequent retries carry no log entries.
    if agent_cleanup_capacity_retry(current, mutation) {
        return if current.status == AgentStatus::Stopping {
            AppendCapacity::StopOrFailure
        } else {
            AppendCapacity::Delete
        };
    }
    if delete_evidence_matches(current, mutation)
        || cleanup_completion_capacity(current, mutation) == Some(AppendCapacity::Delete)
    {
        AppendCapacity::Delete
    } else if stop_evidence_matches(current, mutation)
        || startup_failure_evidence_matches(current, mutation)
        || capacity_failure_evidence_matches(
            current,
            mutation,
            current.operation_lease().map(|lease| lease.op_kind),
        )
        || cleanup_completion_capacity(current, mutation) == Some(AppendCapacity::StopOrFailure)
    {
        AppendCapacity::StopOrFailure
    } else {
        AppendCapacity::Normal
    }
}

pub(super) fn capacity_failure_evidence_matches(
    current: &Agent,
    mutation: &AgentWorkMutation,
    operation: Option<MajorOpKind>,
) -> bool {
    let next = &mutation.agent;
    current.status.is_live()
        && current.requested_stop_reason.is_none()
        && next.status == AgentStatus::Failed
        && next.work.is_settled()
        && next.work.lease.is_none()
        && next.updated_at == mutation.appended_at
        && failure_matches(current, &mutation.agent_logs, operation).is_some_and(|failure| {
            failure.class == AGENT_LOG_CAPACITY_FAILURE && Some(&failure) == next.failure.as_ref()
        })
        && transition_event_matches(current, mutation, AgentStatus::Failed)
}

/// Owner-requested stop is a prerequisite for deletion of a live Agent. Only
/// its validated finite completions (or single bounded retry marker) may cross
/// the stop ceiling; ordinary work and conversation settlement never may.
pub(super) fn stop_can_use_delete_reserve(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    current.status == AgentStatus::Stopping
        && current.requested_stop_reason.is_some()
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StopAgent && lease.op_fence == mutation.fence
        })
        && (stop_evidence_matches(current, mutation)
            || cleanup_completion_capacity(current, mutation)
                == Some(AppendCapacity::StopOrFailure)
            || agent_cleanup_capacity_retry(current, mutation))
}

/// The final terminal write is unreachable unless its preceding cleanup steps
/// can also complete. Only finite, forward progress gets this headroom; retry
/// records must not consume the reserve indefinitely. The transaction validates
/// the full publication, including close receipts and parent absence proofs,
/// before selecting capacity here.
fn cleanup_completion_capacity(
    current: &Agent,
    mutation: &AgentWorkMutation,
) -> Option<AppendCapacity> {
    let next = &mutation.agent;
    let lease = current.operation_lease()?;
    if current.status != next.status
        || next.updated_at != mutation.appended_at
        || next.requested_stop_reason != current.requested_stop_reason
        || next.operation_lease() != Some(lease)
        || lease.op_fence != mutation.fence
        || lease.owner_member != mutation.holder
        || !mutation.agent_logs.is_empty()
    {
        return None;
    }
    let [receipt] = next
        .work
        .receipts
        .strip_prefix(current.work.receipts.as_slice())?
    else {
        return None;
    };
    if receipt.completed_at != mutation.appended_at
        || current
            .work
            .receipts
            .iter()
            .any(|held| held.effect == receipt.effect)
    {
        return None;
    }
    match (current.status, lease.op_kind, receipt.effect) {
        (AgentStatus::Stopping, MajorOpKind::StopAgent, AgentEffect::CloseProcess)
            if current.requested_stop_reason.is_some() =>
        {
            Some(AppendCapacity::StopOrFailure)
        }
        (
            AgentStatus::Deleting,
            MajorOpKind::DeleteAgent,
            AgentEffect::CloseProcess | AgentEffect::RemoveHome | AgentEffect::RemoveWorktree,
        ) => Some(AppendCapacity::Delete),
        _ => None,
    }
}

fn stop_evidence_matches(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let next = &mutation.agent;
    let Some(reason) = next.stop_reason.as_ref() else {
        return false;
    };
    current.status == AgentStatus::Stopping
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::StopAgent && lease.op_fence == mutation.fence
        })
        && next.status == AgentStatus::Stopped
        && next.stopped_at.as_deref() == Some(&mutation.appended_at)
        && next.updated_at == mutation.appended_at
        && next.requested_stop_reason.is_none()
        && matches!(
            mutation.agent_logs.as_slice(),
            [AgentLogKind::Stopped { reason: logged }]
                | [AgentLogKind::TurnInterrupted { .. }, AgentLogKind::Stopped { reason: logged }]
                | [AgentLogKind::TurnInterrupted { .. }, AgentLogKind::FirstMessageChanged {
                    state: FirstMessageDelivery::Failed, ..
                }, AgentLogKind::Stopped { reason: logged }]
                if logged == reason.as_str()
        )
        && transition_event_matches(current, mutation, AgentStatus::Stopped)
}

fn startup_failure_evidence_matches(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let next = &mutation.agent;
    let Some(failure) = next.failure.as_ref() else {
        return false;
    };
    current.status == AgentStatus::Starting
        && next.status == AgentStatus::Failed
        && next.updated_at == mutation.appended_at
        && failure_matches(
            current,
            &mutation.agent_logs,
            current.operation_lease().map(|lease| lease.op_kind),
        )
        .is_some_and(|logged| logged == *failure)
        && transition_event_matches(current, mutation, AgentStatus::Failed)
}

fn failure_matches(
    current: &Agent,
    logs: &[AgentLogKind],
    operation: Option<MajorOpKind>,
) -> Option<TypedFailure> {
    match (operation, logs) {
        (
            Some(MajorOpKind::StartAgent),
            [AgentLogKind::InitialPreparationFailed { stage, failure }],
        ) if preparation_stage_matches(current, *stage) => Some(failure.clone()),
        (Some(MajorOpKind::Turn), [AgentLogKind::LifecycleCapacityExhausted { failure }]) => {
            Some(failure.clone())
        }
        _ => None,
    }
}

fn preparation_stage_matches(agent: &Agent, stage: AgentPreparationStage) -> bool {
    if agent.status != AgentStatus::Starting {
        return false;
    }
    let open_intent = agent.operation_lease().is_some_and(|lease| {
        lease.op_kind == MajorOpKind::StartAgent
            && lease.phase == OpExecPhase::Executing
            && agent.work.cleanup_debt.iter().any(|debt| {
                debt.is_open()
                    && debt.operation_id
                        == lease
                            .effect_keys(agent.id.as_str())
                            .supervisor_operation_key("open_agent_complete")
                            .as_str()
                    && debt.request_sha256.len() == 64
                    && debt
                        .request_sha256
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
    });
    let before_open = agent.work.original_open.is_none() && !open_intent;
    match stage {
        AgentPreparationStage::WaitForWorkspace => agent.has_no_runtime_effects(),
        AgentPreparationStage::OpenConversation => open_intent,
        AgentPreparationStage::PublishReady => agent.work.original_open.is_some(),
        AgentPreparationStage::InstallSkill => {
            before_open
                && agent
                    .work
                    .resolved_skills
                    .as_ref()
                    .is_some_and(|skills| !skills.is_empty())
        }
        AgentPreparationStage::AddWorktree | AgentPreparationStage::MaterializeHome => {
            let effect = if stage == AgentPreparationStage::AddWorktree {
                AgentEffect::AddWorktree
            } else {
                AgentEffect::MaterializeHome
            };
            before_open
                && !agent
                    .work
                    .receipts
                    .iter()
                    .any(|receipt| receipt.effect == effect)
        }
    }
}

fn delete_evidence_matches(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    let next = &mutation.agent;
    current.status == AgentStatus::Deleting
        && current.operation_lease().is_some_and(|lease| {
            lease.op_kind == MajorOpKind::DeleteAgent && lease.op_fence == mutation.fence
        })
        && next.status == AgentStatus::Deleted
        && next.deleted_at.as_deref() == Some(&mutation.appended_at)
        && next.updated_at == mutation.appended_at
        && matches!(mutation.agent_logs.as_slice(), [AgentLogKind::Deleted])
        && match mutation.sandbox_event.as_ref() {
            None => true,
            Some(SandboxEventKind::AgentDeleted { agent_id }) => agent_id == &next.id,
            Some(_) => false,
        }
}

fn transition_event_matches(
    current: &Agent,
    mutation: &AgentWorkMutation,
    terminal: AgentStatus,
) -> bool {
    match mutation.sandbox_event.as_ref() {
        None => true,
        Some(SandboxEventKind::AgentStatusChanged { agent_id, from, to }) => {
            agent_id == &mutation.agent.id && *from == current.status && *to == terminal
        }
        Some(_) => false,
    }
}
