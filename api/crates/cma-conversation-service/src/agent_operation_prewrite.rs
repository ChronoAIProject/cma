use super::*;
use crate::operation_prewrite::rules::{prewrite_rollback, Rollback, RollbackPlan};

// formal: core — Apply the selected original rollback to its exact retained turn or approval snapshot. | operation_prewrite::rules::prewrite_rollback
pub(super) fn append_pre_write_rollback(
    current: &Agent,
    next: &mut Agent,
    prepared: &PreparedAgentOperation,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
    deferred: Option<String>,
) -> Result<(), AgentOperationError> {
    let captured = match &prepared.rollback {
        PreWriteRollback::Settings(settings) => Rollback::Settings(settings),
        PreWriteRollback::NewTurn => Rollback::NewTurn,
        PreWriteRollback::Approval(snapshot) => Rollback::Approval(snapshot),
        PreWriteRollback::WaitingApproval => Rollback::WaitingApproval,
        PreWriteRollback::None => Rollback::Unchanged,
    };
    match prewrite_rollback(
        current.status,
        current.conversation.active_turn,
        prepared.turn_sequence,
        captured,
    ) {
        RollbackPlan::RestoreSettings(previous) => {
            next.conversation.settings = previous.clone();
        }
        RollbackPlan::ClearTurn => {
            next.conversation.active_turn = None;
            if let Some(task) = next.conversation.observations.task_acceptance.as_mut() {
                task.conclude(
                    prepared.turn_sequence,
                    Some(layer2_core::sandbox::task_acceptance::TaskAcceptanceReason::ExecutionFailed),
                );
            }
            next.transition(AgentStatus::Ready, at.to_owned(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::TurnFailed {
                turn_sequence: prepared.turn_sequence,
                failure: TypedFailure {
                    class: if deferred.is_some() {
                        layer2_core::sandbox::agent_io::SOURCE_DEFERRED_FAILURE.into()
                    } else {
                        "input_not_written".into()
                    },
                    detail: deferred
                        .unwrap_or_else(|| "the message did not reach the runtime writer".into()),
                },
            });
            logs.push(AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::Ready,
            });
        }
        RollbackPlan::NotifyApproval {
            snapshot,
            change_status,
        } => {
            logs.push(AgentLogKind::ApprovalRequested {
                approval_id: snapshot.approval_id.clone(),
                action: snapshot.action.clone(),
                detail: snapshot.detail.clone(),
                runtime_locator: snapshot.runtime_locator.clone(),
            });
            if change_status {
                next.transition(AgentStatus::WaitingApproval, at.to_owned(), None)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                logs.push(AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::WaitingApproval,
                });
            }
        }
        RollbackPlan::WaitForApproval => {
            next.transition(AgentStatus::WaitingApproval, at.to_owned(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::StatusChanged {
                from: AgentStatus::Working,
                to: AgentStatus::WaitingApproval,
            });
        }
        RollbackPlan::Keep => {}
    }
    Ok(())
}
