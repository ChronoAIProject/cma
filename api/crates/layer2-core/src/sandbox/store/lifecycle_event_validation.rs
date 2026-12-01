use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{AgentLogKind, AgentStatus, Sandbox, SandboxEventKind, SandboxStatus};

use super::lifecycle_agent_validation::AgentPhase;
use super::{SandboxLifecycleMutation, SandboxStoreError};

pub(super) fn validate_lifecycle_events(
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
    phase: AgentPhase,
) -> Result<(), SandboxStoreError> {
    let expected = match phase {
        AgentPhase::Pause | AgentPhase::Reopen | AgentPhase::QueueProgress => mutation
            .agents
            .iter()
            .filter(|change| !matches!(phase, AgentPhase::Pause) || !change.logs.is_empty())
            .map(|change| SandboxEventKind::AgentStatusChanged {
                agent_id: change.agent.id.clone(),
                from: match phase {
                    AgentPhase::Pause => previous_status(&change.logs),
                    AgentPhase::Reopen => AgentStatus::Paused,
                    AgentPhase::QueueProgress => AgentStatus::Ready,
                    _ => unreachable!(),
                },
                to: change.agent.status,
            })
            .collect(),
        AgentPhase::QueueRecovery | AgentPhase::QueueCompletion => Vec::new(),
        AgentPhase::SandboxOnly => sandbox_only_events(current, mutation)?,
    };
    if mutation.events != expected {
        return Err(invalid(
            "lifecycle events do not exactly describe the transition",
        ));
    }
    Ok(())
}

fn sandbox_only_events(
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
) -> Result<Vec<SandboxEventKind>, SandboxStoreError> {
    let next = &mutation.sandbox;
    if let Some(receipt) = next
        .lifecycle
        .unpublished_recovery
        .as_ref()
        .and_then(|recovery| recovery.quiescence.as_ref())
        .filter(|_| {
            current
                .lifecycle
                .unpublished_recovery
                .as_ref()
                .is_some_and(|recovery| recovery.quiescence.is_none())
        })
    {
        return Ok(vec![SandboxEventKind::RuntimeRecoveryQuiesced {
            receipt: Box::new(receipt.clone()),
        }]);
    }
    if current.credential.current != next.credential.current {
        return Ok(vec![SandboxEventKind::CredentialChanged {
            key_generation: next.credential.key_generation,
        }]);
    }
    if next.status == SandboxStatus::Failed {
        let failure = next
            .failure
            .clone()
            .ok_or_else(|| invalid("failed lifecycle has no failure"))?;
        return Ok(vec![SandboxEventKind::Failed { failure }]);
    }
    if current.status != next.status {
        let mut events = vec![SandboxEventKind::StatusChanged {
            from: current.status,
            to: next.status,
        }];
        if next.status == SandboxStatus::Active {
            let lease = current
                .operation_lease()
                .ok_or_else(|| invalid("active publication has no recovery lease"))?;
            match (current.status, lease.op_kind, lease.phase) {
                (SandboxStatus::Reviving, MajorOpKind::ReviveSandbox, OpExecPhase::Executing) => {
                    events.push(SandboxEventKind::Revived);
                }
                (
                    SandboxStatus::Pausing,
                    MajorOpKind::PauseSandbox,
                    OpExecPhase::FencingRollback,
                ) => {}
                (
                    SandboxStatus::Rotating,
                    MajorOpKind::UpdateSandboxImage,
                    OpExecPhase::Executing,
                ) => {
                    let update = current.runtime_update_request().ok_or_else(|| {
                        invalid("rotation publication has no pinned update target")
                    })?;
                    events.push(SandboxEventKind::Rotated {
                        runtime_version: update.target_version.clone(),
                    });
                }
                _ => return Err(invalid("active publication has no recovery operation")),
            }
        }
        return Ok(events);
    }
    Ok(Vec::new())
}

fn previous_status(logs: &[AgentLogKind]) -> AgentStatus {
    match logs.first() {
        Some(AgentLogKind::StatusChanged { from, .. }) => *from,
        _ => AgentStatus::Paused,
    }
}

const fn invalid(detail: &'static str) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(detail)
}
