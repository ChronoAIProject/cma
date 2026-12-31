use cma_conversation_domain::lifecycle_report::{
    active_publication, agent_status_source, lifecycle_report, ActivePublication,
    AgentStatusSource, LifecycleReport,
};
use cma_conversation_domain::lifecycle_states::{LifecycleOperation, OperationPhase};

use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::task_status::sandbox_state;
use crate::sandbox::{AgentLogKind, AgentStatus, Sandbox, SandboxEventKind, SandboxStatus};

use super::{SandboxLifecycleMutation, SandboxStoreError};

pub(super) fn validate_lifecycle_events(
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
    operation: Option<MajorOpKind>,
) -> Result<(), SandboxStoreError> {
    let mut expected = sandbox_events(current, mutation)?;
    let source = agent_status_source(operation.map(lifecycle_operation));
    expected.extend(mutation.agents.iter().filter_map(|change| {
        let from = match source {
            AgentStatusSource::Unreported => return None,
            AgentStatusSource::Logged => previous_status(&change.logs)?,
            AgentStatusSource::Paused => AgentStatus::Paused,
        };
        Some(SandboxEventKind::AgentStatusChanged {
            agent_id: change.agent.id.clone(),
            from,
            to: change.agent.status,
        })
    }));
    if mutation.events != expected {
        return Err(invalid(
            "lifecycle events do not exactly describe the transition",
        ));
    }
    Ok(())
}

fn sandbox_events(
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
) -> Result<Vec<SandboxEventKind>, SandboxStoreError> {
    let next = &mutation.sandbox;
    let quiesced = next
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
        });
    match lifecycle_report(
        quiesced.is_some(),
        current.credential.current != next.credential.current,
        next.status == SandboxStatus::Failed,
        current.status != next.status,
    ) {
        LifecycleReport::RecoveryQuiesced => Ok(quiesced
            .into_iter()
            .map(|receipt| SandboxEventKind::RuntimeRecoveryQuiesced {
                receipt: Box::new(receipt.clone()),
            })
            .collect()),
        LifecycleReport::CredentialChanged => Ok(vec![SandboxEventKind::CredentialChanged {
            key_generation: next.credential.key_generation,
        }]),
        LifecycleReport::Failed => {
            let failure = next
                .failure
                .clone()
                .ok_or_else(|| invalid("failed lifecycle has no failure"))?;
            Ok(vec![SandboxEventKind::Failed { failure }])
        }
        LifecycleReport::StatusChanged => status_events(current, next),
        LifecycleReport::Nothing => Ok(Vec::new()),
    }
}

fn status_events(
    current: &Sandbox,
    next: &Sandbox,
) -> Result<Vec<SandboxEventKind>, SandboxStoreError> {
    let mut events = vec![SandboxEventKind::StatusChanged {
        from: current.status,
        to: next.status,
    }];
    if next.status == SandboxStatus::Active {
        let lease = current
            .operation_lease()
            .ok_or_else(|| invalid("active publication has no recovery lease"))?;
        match active_publication(
            sandbox_state(current.status),
            lifecycle_operation(lease.op_kind),
            operation_phase(lease.phase),
        ) {
            Some(ActivePublication::Revived) => events.push(SandboxEventKind::Revived),
            Some(ActivePublication::PauseRolledBack) => {}
            Some(ActivePublication::Rotated) => {
                let update = current
                    .runtime_update_request()
                    .ok_or_else(|| invalid("rotation publication has no pinned update target"))?;
                events.push(SandboxEventKind::Rotated {
                    runtime_version: update.target_version.clone(),
                });
            }
            None => return Err(invalid("active publication has no recovery operation")),
        }
    }
    Ok(events)
}

const fn lifecycle_operation(kind: MajorOpKind) -> LifecycleOperation {
    match kind {
        MajorOpKind::PauseSandbox => LifecycleOperation::PauseSandbox,
        MajorOpKind::ReviveSandbox => LifecycleOperation::ReviveSandbox,
        MajorOpKind::UpdateSandboxImage => LifecycleOperation::UpdateSandboxImage,
        _ => LifecycleOperation::Other,
    }
}

const fn operation_phase(phase: OpExecPhase) -> OperationPhase {
    match phase {
        OpExecPhase::Executing => OperationPhase::Executing,
        OpExecPhase::FencingRollback => OperationPhase::FencingRollback,
    }
}

fn previous_status(logs: &[AgentLogKind]) -> Option<AgentStatus> {
    logs.iter().find_map(|log| match log {
        AgentLogKind::StatusChanged { from, .. } => Some(*from),
        _ => None,
    })
}

const fn invalid(detail: &'static str) -> SandboxStoreError {
    SandboxStoreError::InvalidTransaction(detail)
}
