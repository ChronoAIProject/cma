verus! {

pub open spec fn preflight_lock_rule<C, D>(
    fields: &LockFields<'_, C, D>, result: &Result<PreflightPlan<'_>, &str>,
) -> bool {
    let has_lock_fields = fields.fence is Some && fields.expires_at is Some
        && fields.holder is Some && fields.pending is Some && fields.strict is Some;
    let pending_valid = fields.pending == Some(false) || (
        (fields.holder matches Some(holder) && holder@.len() > 0)
        && fields.pending_checksum is Some && fields.pending_label is Some && fields.pending_command is Some
    );
    match result {
        Err(reason) => if has_lock_fields {
            !pending_valid && reason@ == "invalid pending effect"@
        } else {
            reason@ == "invalid migration lock"@
        },
        Ok(plan) => has_lock_fields && pending_valid && fields.strict == Some(plan.check_activation)
            && fields.active == plan.active,
    }
}

pub open spec fn activation_receipt_rule<T>(row: Option<&T>, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> row is Some
    &&& result matches Err(reason) ==> reason@ == "migration activation receipt missing"@
}

pub open spec fn active_checksum_rule(observed: Option<&str>, expected: &str, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> (observed matches Some(checksum) && checksum@ == expected@)
    &&& result matches Err(reason) ==> reason@ == "active migration checksum mismatch"@
}

pub open spec fn namespace_exists_rule(command_code: Option<i32>, result: bool) -> bool {
    result <==> command_code == Some(48)
}

pub open spec fn ledger_write_rule(step: &LedgerWrite, matched: u64, result: Result<(), &str>) -> bool {
    &&& result is Ok <==> matched == 1
    &&& result matches Err(reason) ==> match step {
        LedgerWrite::Renew => reason@ == "migration lease lost"@,
        LedgerWrite::Dispatch => reason@ == "migration dispatch fence lost"@,
        LedgerWrite::Acknowledge => reason@ == "migration effect acknowledgement fence lost"@,
        LedgerWrite::FinishAttempt => reason@ == "migration attempt changed"@,
    }
}

pub open spec fn ledger_finish_rule(success: bool, preserve_completion: bool, result: &FinishPlan) -> bool {
    &&& result.outcome@ == if success { "completed"@ } else { "failed"@ }
    &&& result.clear_holder <==> success
    &&& result.require_idle <==> success
    &&& result.insert_completion <==> success && !preserve_completion
}

pub open spec fn completion_state_rule<T>(row: Option<T>, result: &CompletionState<T>) -> bool {
    &&& result is NotCompleted <==> row is None
    &&& result matches CompletionState::Inspect(value) ==> row == Some(*value)
}


pub open spec fn effect_dispatched_rule(pending: Option<bool>, result: bool) -> bool {
    result <==> pending == Some(true)
}

}

verus! {

pub open spec fn ledger_lease_selector_rule(service: &str, lease: &ActiveLease<'_>, result: &LeaseSelector<'_>) -> bool {
    (result.service, result.migration, result.checksum, result.holder, result.fence)
        == (service, lease.migration, lease.checksum, lease.holder, lease.fence)
}

pub open spec fn ledger_dispatch_rule<T>(digest: &str, label: &str, command: &T, result: &LedgerDispatch<'_, T>) -> bool {
    (result.digest, result.label, result.command) == (digest, label, command)
}

pub open spec fn ledger_ack_steps_rule(
    attempt: &str, fence: i64, digest: &str, outcome: &str, steps: Seq<AcknowledgeLedger<'_>>,
) -> bool {
    steps == seq![
        AcknowledgeLedger::Clear { pending_checksum: digest },
        AcknowledgeLedger::Record { attempt, fence, digest, outcome },
    ]
}

pub open spec fn linked_completion_rule<T>(link: &Option<T>, result: &Result<T, &str>) -> bool {
    match link {
        Some(value) => result == &Ok(*value),
        None => result matches Err(reason) && reason@ == "migration completion drift"@,
    }
}

pub open spec fn finish_lock_observation_rule<T>(lock: &Option<T>, result: &Result<T, &str>) -> bool {
    match lock {
        Some(value) => result == &Ok(*value),
        None => result matches Err(reason) && reason@ == "migration lease lost"@,
    }
}

pub open spec fn ledger_receipt_rule(service: &str, lease: &ActiveLease<'_>, result: &LedgerReceipt<'_>) -> bool {
    (result.service, result.migration, result.checksum, result.attempt, result.fence)
        == (service, lease.migration, lease.checksum, lease.holder, lease.fence)
}

pub open spec fn legacy_claim_rule(legacy: bool, attempt: &str, result: &ClaimIntent<'_>) -> bool {
    result.legacy == legacy && !result.followup && result.attempt == attempt
}

pub open spec fn followup_claim_rule(attempt: &str, result: &ClaimIntent<'_>) -> bool {
    !result.legacy && result.followup && result.attempt == attempt
}

}
