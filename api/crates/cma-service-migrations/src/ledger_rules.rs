//! Decisions for inspecting and settling a migration ledger lease.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LockFields<'a, Clock, Command> {
    pub fence: Option<i64>,
    pub expires_at: Option<&'a Clock>,
    pub holder: Option<&'a str>,
    pub pending: Option<bool>,
    pub strict: Option<bool>,
    pub pending_checksum: Option<&'a str>,
    pub pending_label: Option<&'a str>,
    pub pending_command: Option<&'a Command>,
    pub active: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct PreflightPlan<'a> {
    pub check_activation: bool,
    pub active: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures preflight_lock_rule(&fields, &result)))]
pub fn plan_ledger_preflight<Clock, Command>(
    fields: LockFields<'_, Clock, Command>,
) -> Result<PreflightPlan<'_>, &'static str> {
    let (Some(_), Some(_), Some(holder), Some(pending), Some(strict)) = (
        fields.fence, fields.expires_at, fields.holder, fields.pending, fields.strict,
    ) else {
        return Err("invalid migration lock");
    };
    if pending && (holder.is_empty() || fields.pending_checksum.is_none()
        || fields.pending_label.is_none() || fields.pending_command.is_none())
    {
        return Err("invalid pending effect");
    }
    Ok(PreflightPlan { check_activation: strict, active: fields.active })
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures activation_receipt_rule(row, result)))]
pub fn require_activation_receipt<T>(row: Option<&T>) -> Result<(), &'static str> {
    if row.is_some() {
        Ok(())
    } else {
        Err("migration activation receipt missing")
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures active_checksum_rule(observed, expected, result)))]
pub fn check_active_checksum(observed: Option<&str>, expected: &str) -> Result<(), &'static str> {
    if matches!(observed, Some(checksum) if checksum == expected) {
        Ok(())
    } else {
        Err("active migration checksum mismatch")
    }
}

// MongoDB 8.0.13 defines NamespaceExists as 48 in src/mongo/base/error_codes.yml.
#[cfg_attr(verus_keep_ghost, verus_verify)]
const NAMESPACE_EXISTS: i32 = 48;

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures namespace_exists_rule(command_code, result)))]
pub fn migration_namespace_exists(command_code: Option<i32>) -> bool {
    matches!(command_code, Some(code) if code == NAMESPACE_EXISTS)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum LedgerWrite {
    Renew,
    Dispatch,
    Acknowledge,
    FinishAttempt,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_write_rule(&step, matched, result)))]
pub fn confirm_ledger_write(step: LedgerWrite, matched: u64) -> Result<(), &'static str> {
    if matched == 1 {
        return Ok(());
    }
    Err(match step {
        LedgerWrite::Renew => "migration lease lost",
        LedgerWrite::Dispatch => "migration dispatch fence lost",
        LedgerWrite::Acknowledge => "migration effect acknowledgement fence lost",
        LedgerWrite::FinishAttempt => "migration attempt changed",
    })
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct FinishPlan {
    pub outcome: &'static str,
    pub clear_holder: bool,
    pub require_idle: bool,
    pub insert_completion: bool,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_finish_rule(success, preserve_completion, &result)))]
pub fn plan_ledger_finish(success: bool, preserve_completion: bool) -> FinishPlan {
    FinishPlan {
        outcome: if success { "completed" } else { "failed" },
        clear_holder: success,
        require_idle: success,
        insert_completion: success && !preserve_completion,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures completion_state_rule(row, &result)))]
pub fn completion_state<T>(row: Option<T>) -> CompletionState<T> {
    match row {
        Some(row) => CompletionState::Inspect(row),
        None => CompletionState::NotCompleted,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum CompletionState<T> {
    Inspect(T),
    NotCompleted,
}


#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures effect_dispatched_rule(pending, result)))]
pub fn effect_was_dispatched(pending: Option<bool>) -> bool {
    matches!(pending, Some(true))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActiveLease<'a> {
    pub migration: &'a str,
    pub checksum: &'a str,
    pub holder: &'a str,
    pub fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LeaseSelector<'a> {
    pub service: &'a str,
    pub migration: &'a str,
    pub checksum: &'a str,
    pub holder: &'a str,
    pub fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_lease_selector_rule(service, &lease, &result)))]
pub fn ledger_lease_selector<'a>(service: &'a str, lease: ActiveLease<'a>) -> LeaseSelector<'a> {
    LeaseSelector {
        service,
        migration: lease.migration,
        checksum: lease.checksum,
        holder: lease.holder,
        fence: lease.fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerDispatch<'a, T> {
    pub digest: &'a str,
    pub label: &'a str,
    pub command: &'a T,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_dispatch_rule(digest, label, command, &result)))]
pub fn ledger_dispatch<'a, T>(digest: &'a str, label: &'a str, command: &'a T) -> LedgerDispatch<'a, T> {
    LedgerDispatch { digest, label, command }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum AcknowledgeLedger<'a> {
    Clear { pending_checksum: &'a str },
    Record { attempt: &'a str, fence: i64, digest: &'a str, outcome: &'a str },
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_ack_steps_rule(attempt, fence, digest, outcome, result@)))]
pub fn ledger_acknowledgement_steps<'a>(
    attempt: &'a str,
    fence: i64,
    digest: &'a str,
    outcome: &'a str,
) -> [AcknowledgeLedger<'a>; 2] {
    [
        AcknowledgeLedger::Clear { pending_checksum: digest },
        AcknowledgeLedger::Record { attempt, fence, digest, outcome },
    ]
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures linked_completion_rule(&link, &result)))]
pub fn require_completion_link<T>(link: Option<T>) -> Result<T, &'static str> {
    match link {
        Some(value) => Ok(value),
        None => Err("migration completion drift"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures finish_lock_observation_rule(&lock, &result)))]
pub fn finish_lock_observation<T>(lock: Option<T>) -> Result<T, &'static str> {
    match lock {
        Some(value) => Ok(value),
        None => Err("migration lease lost"),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct LedgerReceipt<'a> {
    pub service: &'a str,
    pub migration: &'a str,
    pub checksum: &'a str,
    pub attempt: &'a str,
    pub fence: i64,
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ledger_receipt_rule(service, &lease, &result)))]
pub fn ledger_receipt<'a>(service: &'a str, lease: ActiveLease<'a>) -> LedgerReceipt<'a> {
    LedgerReceipt {
        service,
        migration: lease.migration,
        checksum: lease.checksum,
        attempt: lease.holder,
        fence: lease.fence,
    }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures legacy_claim_rule(legacy, attempt, &result)))]
pub fn fresh_claim(legacy: bool, attempt: &str) -> ClaimIntent<'_> {
    ClaimIntent { legacy, followup: false, attempt }
}

#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures followup_claim_rule(attempt, &result)))]
pub fn followup_claim(attempt: &str) -> ClaimIntent<'_> {
    ClaimIntent { legacy: false, followup: true, attempt }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ClaimIntent<'a> {
    pub legacy: bool,
    pub followup: bool,
    pub attempt: &'a str,
}

#[cfg(test)]
#[path = "ledger_rules_tests.rs"]
mod tests;
