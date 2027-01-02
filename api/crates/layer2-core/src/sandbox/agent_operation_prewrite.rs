use super::*;
use cma_operation_runner::fenced_timeout::turn_delivery_recovery::{
    turn_pre_write_plan, TurnRollbackKind, TurnRollbackPlan,
};
use cma_operation_runner::fenced_timeout::turn_rules::{turn_approval_rollback, ApprovalRollback};

// formal: blocked — Apply the selected rollback to Agent state and append its events. | state transition and owned log payloads | turn_delivery_recovery::turn_pre_write_plan selects the disposition. turn_rules::turn_approval_rollback checks approval custody before this interpreter reads the original request snapshot. | sandbox::agent_operation_tests::turn_control_cases::interrupt_pre_write_failure_restores_waiting_for_approval
pub(super) fn append_pre_write_rollback(
    current: &Agent,
    next: &mut Agent,
    prepared: &PreparedAgentOperation,
    at: &str,
    logs: &mut Vec<AgentLogKind>,
    deferred: Option<String>,
) -> Result<(), AgentOperationError> {
    let kind = match &prepared.rollback {
        PreWriteRollback::Settings(_) => TurnRollbackKind::Settings,
        PreWriteRollback::NewTurn => TurnRollbackKind::NewTurn,
        PreWriteRollback::Approval(_) => TurnRollbackKind::ApprovalAnswer,
        PreWriteRollback::WaitingApproval => TurnRollbackKind::InterruptedApproval,
        PreWriteRollback::None => TurnRollbackKind::None,
    };
    let plan = turn_pre_write_plan(
        kind,
        current.status,
        current.conversation.active_turn,
        prepared.turn_sequence,
        deferred.is_some(),
    );
    match plan {
        TurnRollbackPlan::RestoreSettings => {
            let PreWriteRollback::Settings(previous) = &prepared.rollback else {
                unreachable!("the rollback plan selected its saved settings");
            };
            next.conversation.settings = previous.clone();
        }
        TurnRollbackPlan::FailTurn { source_deferred } => {
            next.conversation.active_turn = None;
            if let Some(task) = next.conversation.observations.task_acceptance.as_mut() {
                task.conclude(
                    prepared.turn_sequence,
                    Some(super::super::task_acceptance::TaskAcceptanceReason::ExecutionFailed),
                );
            }
            next.transition(AgentStatus::Ready, at.to_owned(), None)
                .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
            logs.push(AgentLogKind::TurnFailed {
                turn_sequence: prepared.turn_sequence,
                failure: TypedFailure {
                    class: if source_deferred {
                        super::super::agent_io::SOURCE_DEFERRED_FAILURE.into()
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
        TurnRollbackPlan::Approval { answer } => {
            let step = turn_approval_rollback(
                answer,
                current.status == AgentStatus::Working,
                current.status == AgentStatus::WaitingApproval,
                current.conversation.active_turn,
                prepared.turn_sequence,
            );
            if matches!(
                step,
                ApprovalRollback::RestoreRequest | ApprovalRollback::RestoreRequestAndStatus
            ) {
                let PreWriteRollback::Approval(snapshot) = &prepared.rollback else {
                    return Err(AgentOperationError::Corrupt(
                        "approval rollback lost its request".into(),
                    ));
                };
                logs.push(AgentLogKind::ApprovalRequested {
                    approval_id: snapshot.approval_id.clone(),
                    action: snapshot.action.clone(),
                    detail: snapshot.detail.clone(),
                    runtime_locator: snapshot.runtime_locator.clone(),
                });
            }
            if matches!(
                step,
                ApprovalRollback::RestoreStatus | ApprovalRollback::RestoreRequestAndStatus
            ) {
                next.transition(AgentStatus::WaitingApproval, at.to_owned(), None)
                    .map_err(|error| AgentOperationError::Corrupt(error.to_string()))?;
                logs.push(AgentLogKind::StatusChanged {
                    from: AgentStatus::Working,
                    to: AgentStatus::WaitingApproval,
                });
            }
        }
        TurnRollbackPlan::Keep => {}
    }
    Ok(())
}
