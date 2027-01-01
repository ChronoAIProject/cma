use vstd::prelude::*;
use cma_conversation_service::operation_prewrite::rules::{prewrite_rollback, AgentStatus, Rollback, RollbackPlan};

verus! {
pub fn check_prewrite_rollback(status: AgentStatus, active: Option<u64>, turn: u64, captured: Rollback<u8, u16>) {
    let unrelated = prewrite_rollback(AgentStatus::Working, Some(7), 8, Rollback::<u8, u16>::NewTurn);
    let correct = prewrite_rollback(AgentStatus::Working, Some(8), 8, Rollback::<u8, u16>::NewTurn);
    let approved = prewrite_rollback(AgentStatus::WaitingApproval, Some(8), 8, Rollback::<u8, u16>::Approval(91));
    let settings = prewrite_rollback(AgentStatus::Ready, None, 8, Rollback::<u8, u16>::Settings(12));
    let waiting = prewrite_rollback(AgentStatus::Working, Some(8), 8, Rollback::<u8, u16>::WaitingApproval);
    let actual = prewrite_rollback(status, active, turn, captured);
    let approval_exact = match approved { RollbackPlan::NotifyApproval { snapshot, change_status } => snapshot == 91 && !change_status, _ => false };
    let settings_exact = match settings { RollbackPlan::RestoreSettings(value) => value == 12, _ => false };
    assert(unrelated is Keep && correct is ClearTurn && approval_exact && settings_exact && waiting is WaitForApproval && (actual is ClearTurn ==> active == Some(turn) && status is Working)); // checks prewrite_rollback_rule with operation_prewrite_client::check_prewrite_rollback in operation_prewrite::prewrite_rollback_boundaries
}
}
