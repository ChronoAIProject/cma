//! Public failures from the durable command ledger.

use crate::budget_error::BudgetError;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("command_ledger_error_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(thiserror::Error))]
pub enum CommandLedgerError {
    #[cfg_attr(not(verus_keep_ghost), error(transparent))]
    Budget(BudgetError),
    #[cfg_attr(not(verus_keep_ghost), error("owner budget is exhausted"))]
    OwnerBudgetExhausted { reset_at: u64 },
    #[cfg_attr(
        not(verus_keep_ghost),
        error("new work is temporarily paused; existing work continues")
    )]
    AdmissionPaused,
    #[cfg_attr(not(verus_keep_ghost), error("active session capacity is unavailable"))]
    SessionCapacityUnavailable,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Ask the owner to sign in or an authorized agent outside this Sandbox to answer.")
    )]
    ApprovalRequiresExternalCaller,
    #[cfg_attr(not(verus_keep_ghost), error("invalid command reservation"))]
    Invalid,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("command authority or Agent is unavailable")
    )]
    NotFound,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("command key was already used with different input")
    )]
    IdempotencyConflict,
    #[cfg_attr(not(verus_keep_ghost), error("Agent admission observation is stale"))]
    Conflict,
    #[cfg_attr(
        not(verus_keep_ghost),
        error("response control reservation is temporarily busy")
    )]
    ControlBusy,
    /// The reservation transaction was explicitly aborted and its abort was
    /// acknowledged before any commit could be sent. Callers may refresh the
    /// observation within the original request's retry budget.
    #[cfg_attr(
        not(verus_keep_ghost),
        error("Agent admission reservation was conclusively aborted")
    )]
    KnownAborted,
    #[cfg_attr(not(verus_keep_ghost), error("command worker claim is stale"))]
    StaleClaim,
    #[cfg_attr(not(verus_keep_ghost), error("Agent cannot accept this command"))]
    NotAdmissible,
    #[cfg_attr(not(verus_keep_ghost), error("Agent command queue is full"))]
    QueueFull,
    #[cfg_attr(not(verus_keep_ghost), error("command ledger is corrupt"))]
    Corrupt,
    #[cfg_attr(not(verus_keep_ghost), error("command ledger is unavailable"))]
    Unavailable,
}

impl CommandLedgerError {
    // Rule — Return the public code of the exact command ledger refusal.
    #[cfg_attr(verus_keep_ghost, verus_spec(code => ensures command_ledger_error_code(self, code)))]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Budget(reason) => reason.code(),
            Self::OwnerBudgetExhausted { .. } => BudgetError::OwnerExhausted.code(),
            Self::AdmissionPaused => "admission_paused",
            Self::SessionCapacityUnavailable => "session_capacity_unavailable",
            Self::ApprovalRequiresExternalCaller => "approval_requires_external_caller",
            Self::Invalid => "invalid_agent_command",
            Self::NotFound => "agent_not_found",
            Self::IdempotencyConflict => "agent_command_key_conflict",
            Self::Conflict => "agent_command_admission_conflict",
            Self::ControlBusy => "response_control_busy",
            Self::KnownAborted => "agent_command_admission_conflict",
            Self::StaleClaim => "agent_command_claim_stale",
            Self::NotAdmissible => "agent_command_not_admissible",
            Self::QueueFull => "agent_command_queue_full",
            Self::Corrupt => "agent_command_ledger_corrupt",
            Self::Unavailable => "agent_command_ledger_unavailable",
        }
    }
}
