//! Decide which captured operation effect, if any, to roll back after an unentered write.

pub use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum Rollback<S, A> {
    Settings(S),
    NewTurn,
    Approval(A),
    WaitingApproval,
    Unchanged,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RollbackPlan<S, A> {
    RestoreSettings(S),
    ClearTurn,
    NotifyApproval { snapshot: A, change_status: bool },
    WaitForApproval,
    Keep,
}

// Rule — Restore captured settings exactly. Turn rollback and approval recovery require the original active turn.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures prewrite_rollback_rule(status, active, turn, captured, result)))]
pub fn prewrite_rollback<S, A>(
    status: AgentStatus,
    active: Option<u64>,
    turn: u64,
    captured: Rollback<S, A>,
) -> RollbackPlan<S, A> {
    let working = matches!(status, AgentStatus::Working);
    match captured {
        Rollback::Settings(settings) => RollbackPlan::RestoreSettings(settings),
        Rollback::NewTurn if working && active == Some(turn) => RollbackPlan::ClearTurn,
        Rollback::Approval(snapshot)
            if active == Some(turn)
                && (working || matches!(status, AgentStatus::WaitingApproval)) =>
        {
            RollbackPlan::NotifyApproval {
                snapshot,
                change_status: working,
            }
        }
        Rollback::WaitingApproval if working && active == Some(turn) => {
            RollbackPlan::WaitForApproval
        }
        _ => RollbackPlan::Keep,
    }
}
