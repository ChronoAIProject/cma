//! A retained failure is evidence for retry metadata, never for a completed effect.

use super::{
    AgentWorkMutation, SandboxStoreError, AGENT_LOG_CAPACITY_FAILURE, AGENT_RUNTIME_LEDGER_HOLD,
    AGENT_RUNTIME_STARTUP_HOLD,
};
use crate::sandbox::lifecycle::{ActiveOpLease, MajorOpKind, OpExecPhase};
use crate::sandbox::{Agent, AgentLogEntry, AgentLogKind, AgentStatus, TypedFailure};
use crate::seconds_from_rfc3339;

impl AgentWorkMutation {
    /// Plan a retry under retained operation custody. The store must read the
    /// persisted history tail and perform its fenced update in one transaction.
    pub fn plan_scoped_retry(
        current: &Agent,
        lease: &ActiveOpLease,
        observed_tail: Option<&AgentLogEntry>,
        persisted_tail: Option<&AgentLogEntry>,
        at: &str,
        ready_at: &str,
    ) -> Result<Self, SandboxStoreError> {
        if observed_tail != persisted_tail
            || match persisted_tail {
                Some(tail) => {
                    current.conversation.last_seq == 0
                        || tail.agent_id != current.id
                        || tail.seq != current.conversation.last_seq
                }
                None => current.conversation.last_seq != 0,
            }
        {
            return Err(SandboxStoreError::SequenceConflict);
        }
        let stamp = seconds_from_rfc3339(at).ok_or(SandboxStoreError::Conflict)?;
        let ready = seconds_from_rfc3339(ready_at).ok_or(SandboxStoreError::Conflict)?;
        let millis = |seconds| {
            i64::try_from(seconds)
                .ok()
                .and_then(|seconds| seconds.checked_mul(1_000))
                .ok_or(SandboxStoreError::Conflict)
        };
        let stamp_ms = millis(stamp)?;
        let ready_ms = millis(ready)?;
        if current.operation_lease() != Some(lease)
            || current.operation_fence() != lease.op_fence
            || !matches!(
                (current.status, lease.op_kind),
                (AgentStatus::Starting, MajorOpKind::StartAgent)
                    | (AgentStatus::Stopping, MajorOpKind::StopAgent)
                    | (AgentStatus::Deleting, MajorOpKind::DeleteAgent)
            )
            || lease.phase != OpExecPhase::Executing
            || lease.op_fence == 0
            || lease.op_id.is_empty()
            || lease.owner_member.is_empty()
            || stamp_ms >= lease.lease_until_ms
            || (lease.op_kind == MajorOpKind::StartAgent
                && (stamp_ms >= lease.deadline_at_ms || ready_ms > lease.deadline_at_ms))
            || ready <= stamp
            || seconds_from_rfc3339(&current.updated_at).is_none_or(|updated| updated > stamp)
            || seconds_from_rfc3339(&current.work.ready_at).is_none_or(|due| due > stamp)
        {
            return Err(SandboxStoreError::Conflict);
        }
        let mut agent = current.clone();
        agent.work.ready_at = ready_at.into();
        agent.work.attempts = current
            .work
            .attempts
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        agent.updated_at = at.into();
        agent.revision = current
            .revision
            .checked_add(1)
            .ok_or(SandboxStoreError::Conflict)?;
        Ok(Self {
            expected_agent_revision: current.revision,
            holder: lease.owner_member.clone(),
            fence: lease.op_fence,
            agent,
            worktree: None,
            appended_at: at.into(),
            sandbox_event: None,
            agent_logs: Vec::new(),
        })
    }
}

/// Transient publication evidence. No new field is stored on the Agent or log.
#[derive(Debug, Clone)]
pub struct AgentRepeatedFailure {
    pub mutation: AgentWorkMutation,
    pub marker: AgentLogEntry,
}

/// Select only a matching ordinary failure. Capacity and runtime hold markers retain
/// their own priority, exact-detail contracts and reserve rules.
pub fn plan_agent_repeated_failure(
    current: &Agent,
    last: Option<&AgentLogEntry>,
    failure_class: &str,
    holder: &str,
    fence: u64,
    at: &str,
    ready_at: &str,
) -> Result<Option<AgentRepeatedFailure>, SandboxStoreError> {
    let Some(marker) = last.filter(|entry| {
        entry.agent_id == current.id
            && entry.seq == current.conversation.last_seq
            && retained_operation_failure(&entry.kind, current).is_some_and(|failure| {
                failure.class == failure_class
                    && !failure.class.is_empty()
                    && !matches!(
                        failure.class.as_str(),
                        AGENT_LOG_CAPACITY_FAILURE
                            | AGENT_RUNTIME_LEDGER_HOLD
                            | AGENT_RUNTIME_STARTUP_HOLD
                    )
            })
    }) else {
        return Ok(None);
    };
    let lease = current
        .operation_lease()
        .filter(|lease| lease.owner_member == holder && lease.op_fence == fence)
        .ok_or(SandboxStoreError::Conflict)?;
    Ok(Some(AgentRepeatedFailure {
        marker: marker.clone(),
        mutation: AgentWorkMutation::plan_scoped_retry(current, lease, last, last, at, ready_at)?,
    }))
}

/// Recheck both the observed marker and the entire proposed mutation against
/// the store's own snapshot, including the original lease and revision.
pub fn validate_agent_repeated_failure(
    current: &Agent,
    mutation: &AgentWorkMutation,
    observed: &AgentLogEntry,
    last: Option<&AgentLogEntry>,
) -> Result<(), SandboxStoreError> {
    if last != Some(observed) {
        return Err(SandboxStoreError::Conflict);
    }
    let failure =
        retained_operation_failure(&observed.kind, current).ok_or(SandboxStoreError::Conflict)?;
    let expected = plan_agent_repeated_failure(
        current,
        last,
        &failure.class,
        &mutation.holder,
        mutation.fence,
        &mutation.appended_at,
        &mutation.agent.work.ready_at,
    )?
    .ok_or(SandboxStoreError::Conflict)?
    .mutation;
    if mutation.expected_agent_revision != expected.expected_agent_revision
        || mutation.agent != expected.agent
        || !mutation.agent_logs.is_empty()
        || mutation.worktree.is_some()
        || mutation.sandbox_event.is_some()
    {
        return Err(SandboxStoreError::Conflict);
    }
    Ok(())
}

/// Read a diagnostic associated with the retained operation.
pub(super) fn retained_operation_failure(
    kind: &AgentLogKind,
    agent: &Agent,
) -> Option<TypedFailure> {
    let lease = agent.operation_lease()?;
    match lease.op_kind {
        MajorOpKind::StartAgent if agent.status == AgentStatus::Starting => {
            let (stage, failure) = kind.initial_preparation_failure()?;
            let applicable =
                super::agent_work_evidence_validation::preparation_stage_applicable(agent, stage);
            applicable.then(|| failure.clone())
        }
        MajorOpKind::StopAgent | MajorOpKind::DeleteAgent => {
            let AgentLogKind::Historical { payload, .. } = kind else {
                return None;
            };
            let step = payload["step"].as_str()?;
            if payload["type"].as_str() != Some("work_step_failed")
                || !match lease.op_kind {
                    MajorOpKind::StopAgent => matches!(
                        step,
                        "fence_interaction" | "close_process" | "publish_stopped"
                    ),
                    MajorOpKind::DeleteAgent => matches!(
                        step,
                        "ensure_process_closed"
                            | "remove_home"
                            | "remove_worktree"
                            | "publish_deleted"
                    ),
                    _ => false,
                }
            {
                return None;
            }
            serde_json::from_value(payload["failure"].clone()).ok()
        }
        _ => None,
    }
}

/// Selection only. Stores must validate explicit retained-marker evidence.
pub(super) fn retry_shape(current: &Agent, mutation: &AgentWorkMutation) -> bool {
    current.operation_lease().is_some_and(|lease| {
        matches!(
            lease.op_kind,
            MajorOpKind::StartAgent | MajorOpKind::StopAgent | MajorOpKind::DeleteAgent
        ) && mutation.agent.operation_lease() == Some(lease)
            && mutation.agent.status == current.status
            && mutation.agent.work.attempts == current.work.attempts.saturating_add(1)
            && mutation.agent_logs.is_empty()
    })
}
