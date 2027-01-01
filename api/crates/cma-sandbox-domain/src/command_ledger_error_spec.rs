use crate::budget_error::budget_error_code_rule;

verus! {

pub open spec fn command_ledger_error_code(error: &CommandLedgerError, code: &str) -> bool {
    match error {
        CommandLedgerError::Budget(reason) => budget_error_code_rule(*reason, code),
        CommandLedgerError::OwnerBudgetExhausted { .. } => code@ == "owner_budget_exhausted"@,
        CommandLedgerError::AdmissionPaused => code@ == "admission_paused"@,
        CommandLedgerError::SessionCapacityUnavailable => code@ == "session_capacity_unavailable"@,
        CommandLedgerError::ApprovalRequiresExternalCaller => code@ == "approval_requires_external_caller"@,
        CommandLedgerError::Invalid => code@ == "invalid_agent_command"@,
        CommandLedgerError::NotFound => code@ == "agent_not_found"@,
        CommandLedgerError::IdempotencyConflict => code@ == "agent_command_key_conflict"@,
        CommandLedgerError::Conflict | CommandLedgerError::KnownAborted => code@ == "agent_command_admission_conflict"@,
        CommandLedgerError::ControlBusy => code@ == "response_control_busy"@,
        CommandLedgerError::StaleClaim => code@ == "agent_command_claim_stale"@,
        CommandLedgerError::NotAdmissible => code@ == "agent_command_not_admissible"@,
        CommandLedgerError::QueueFull => code@ == "agent_command_queue_full"@,
        CommandLedgerError::Corrupt => code@ == "agent_command_ledger_corrupt"@,
        CommandLedgerError::Unavailable => code@ == "agent_command_ledger_unavailable"@,
    }
}

} // verus!
