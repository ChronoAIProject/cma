use crate::sandbox::lifecycle::{MajorOpKind, OpExecPhase};
use crate::sandbox::{AgentLogKind, AgentStatus, Sandbox, SandboxEventKind, SandboxStatus};
use cma_operation_runner::fenced_timeout::image_update_rules::{
    image_update_event, ImageUpdateEvent,
};

use super::{SandboxLifecycleMutation, SandboxStoreError};

pub(super) fn validate_lifecycle_events(
    current: &Sandbox,
    mutation: &SandboxLifecycleMutation,
    operation: Option<MajorOpKind>,
) -> Result<(), SandboxStoreError> {
    let mut expected = sandbox_events(current, mutation)?;
    if matches!(
        operation,
        Some(
            MajorOpKind::PauseSandbox
                | MajorOpKind::ReviveSandbox
                | MajorOpKind::UpdateSandboxImage
        )
    ) {
        expected.extend(mutation.agents.iter().filter_map(|change| {
            let from = if operation == Some(MajorOpKind::PauseSandbox) {
                previous_status(&change.logs)?
            } else {
                AgentStatus::Paused
            };
            Some(SandboxEventKind::AgentStatusChanged {
                agent_id: change.agent.id.clone(),
                from,
                to: change.agent.status,
            })
        }));
    }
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
                    let image = current
                        .runtime_update_request()
                        .map(|update| update.target_version.as_str());
                    match image_update_event(current.status, next.status, false, image) {
                        ImageUpdateEvent::Rotated(image) => {
                            events.push(SandboxEventKind::Rotated {
                                runtime_version: image.to_owned(),
                            })
                        }
                        ImageUpdateEvent::MissingImage | ImageUpdateEvent::StatusOnly => {
                            return Err(invalid(
                                "rotation publication has no pinned update target",
                            ));
                        }
                    }
                }
                _ => return Err(invalid("active publication has no recovery operation")),
            }
        }
        return Ok(events);
    }
    Ok(Vec::new())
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
