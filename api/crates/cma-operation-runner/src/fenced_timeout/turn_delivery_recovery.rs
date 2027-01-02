//! Decisions for a runtime refusal and rollback before a write.

use super::turn_delivery_rules::TurnRuntimeWrite;
use super::turn_rules::{turn_approval_rollback, ApprovalRollback};
use cma_sandbox_domain::status::AgentStatus;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("turn_delivery_recovery_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRuntimeRefusal {
    BeforeFunding { funded: bool },
    FundedReadback(TurnRuntimeWrite),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRuntimeRefusalStep {
    ReadFunding,
    Confirmed,
    PreWrite,
    Ambiguous,
}

// Rule — On a runtime refusal, read funding only for a funded message. Preserve confirmation, pre-write failure and ambiguity from that read.
#[cfg_attr(verus_keep_ghost, verus_spec(step =>
    ensures turn_runtime_refusal_result(observation, step),
))]
pub fn turn_runtime_refusal(observation: TurnRuntimeRefusal) -> TurnRuntimeRefusalStep {
    match observation {
        TurnRuntimeRefusal::BeforeFunding { funded: true } => TurnRuntimeRefusalStep::ReadFunding,
        TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Confirmed) => {
            TurnRuntimeRefusalStep::Confirmed
        }
        TurnRuntimeRefusal::FundedReadback(TurnRuntimeWrite::Ambiguous) => {
            TurnRuntimeRefusalStep::Ambiguous
        }
        _ => TurnRuntimeRefusalStep::PreWrite,
    }
}

// Rule — A durable read spends exactly one attempt from the original settlement budget.
#[cfg_attr(verus_keep_ghost, verus_spec(next =>
    ensures turn_settlement_attempt_result(remaining, next),
))]
pub fn turn_settlement_attempt(remaining: usize) -> Option<usize> {
    remaining.checked_sub(1)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRollbackKind {
    Settings,
    NewTurn,
    ApprovalAnswer,
    InterruptedApproval,
    None,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnRollbackPlan {
    Keep,
    RestoreSettings,
    FailTurn { source_deferred: bool },
    Approval(ApprovalRollback),
}

// Rule — Restore saved settings and roll back only the exact active turn. Preserve the approval request and status selected by the approval rule.
#[cfg_attr(verus_keep_ghost, verus_spec(plan =>
    ensures turn_pre_write_plan_result(kind, status, active, turn, deferred, plan),
))]
pub fn turn_pre_write_plan(
    kind: TurnRollbackKind,
    status: AgentStatus,
    active: Option<u64>,
    turn: u64,
    deferred: bool,
) -> TurnRollbackPlan {
    match kind {
        TurnRollbackKind::Settings => TurnRollbackPlan::RestoreSettings,
        TurnRollbackKind::NewTurn
            if matches!(status, AgentStatus::Working) && active == Some(turn) =>
        {
            TurnRollbackPlan::FailTurn {
                source_deferred: deferred,
            }
        }
        TurnRollbackKind::ApprovalAnswer | TurnRollbackKind::InterruptedApproval => {
            TurnRollbackPlan::Approval(turn_approval_rollback(
                matches!(kind, TurnRollbackKind::ApprovalAnswer),
                matches!(status, AgentStatus::Working),
                matches!(status, AgentStatus::WaitingApproval),
                active,
                turn,
            ))
        }
        _ => TurnRollbackPlan::Keep,
    }
}
