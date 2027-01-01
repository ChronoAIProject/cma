verus! {
pub open spec fn reported_retry_attempts_rule(attempts: u32, result: u32) -> bool {
    (attempts == u32::MAX ==> result == u32::MAX)
        && (attempts < u32::MAX ==> result as int == attempts as int + 1)
}
pub open spec fn removal_factor(attempts: u32) -> int {
    if attempts == 0 { 1 } else if attempts == 1 { 2 } else if attempts == 2 { 4 } else if attempts == 3 { 8 } else { 16 }
}
pub open spec fn removal_delay_value(base: int, attempts: u32) -> int {
    let cap = 300_000_000_000int;
    let multiplied = base * removal_factor(attempts);
    if base >= cap { base } else if multiplied >= cap { cap } else { multiplied }
}
pub open spec fn removal_delay_rule(base: u128, attempts: u32, result: u128) -> bool {
    result as int == removal_delay_value(base as int, attempts)
}
pub open spec fn retry_minimum_rule(base: u128, attempts: u32, runtime_hold: bool, deleting: bool, result: u128) -> bool {
    result as int == if runtime_hold {
        removal_delay_value(if base < 30_000_000_000 { 30_000_000_000int } else { base as int }, attempts)
    } else if deleting { removal_delay_value(base as int, attempts) } else { base as int }
}
pub open spec fn apply_retry_floor_rule(minimum: u128, proposed: Option<(u128,bool)>, result: (u128,bool)) -> bool {
    if proposed.is_none() { result == (minimum, false) } else {
        let (delay, parked) = proposed.unwrap();
        result.1 == parked && result.0 >= delay && result.0 >= minimum && (result.0 == delay || result.0 == minimum)
    }
}
pub open spec fn retry_duration_parts_rule(nanos: u128, result: (u64, u32)) -> bool {
    let whole_seconds = nanos as int / 1_000_000_000;
    let subsecond = nanos as int - whole_seconds * 1_000_000_000;
    result.0 as int == whole_seconds % (u64::MAX as int + 1)
        && result.1 as int == subsecond
}

pub open spec fn waiting_failure_rule(class: &str, result: bool) -> bool {
    result == (class@ == "agent_parent_not_ready"@)
}
pub open spec fn manual_hold_rule(reason: &str, revision_churn: bool, result: bool) -> bool {
    result == (reason@ == "raced"@ && revision_churn)
}
pub open spec fn diagnostic_identity_rule(bytes: usize, limit: usize, control_free: bool, result: bool) -> bool {
    result == (1 <= bytes <= limit && control_free)
}
pub open spec fn workspace_wait_retry_rule(prior: Option<u64>, candidate: u64, result: Option<u64>) -> bool {
    (prior.is_none() && result == Some(candidate)) || (prior.is_some() && result.is_none())
}
pub open spec fn workspace_wait_read_rule(revision: Option<u64>, continuation: u8, result: Option<u64>) -> bool {
    (continuation == 0 && result == revision) || (continuation != 0 && result.is_none())
}
pub open spec fn detail_flags_rule(not_applicable: bool, suppressed: bool, result: (bool,bool)) -> bool {
    result.1 == suppressed && result.0 == (!not_applicable && !suppressed)
}
pub open spec fn store_detail_rule(discovery: bool, text: &str, result: UnavailableDetail) -> bool {
    let discovery_deadline = discovery && text@ == "discovery deadline"@;
    let owned_discovery = discovery && text@ == "ownership hint discovery exceeded its deadline"@;
    let write_conflict = text@ == "Agent startup MongoDB WriteConflict (112)"@;
    let transient = text@ == "Agent startup MongoDB TransientTransactionError"@;
    let unknown = text@ == "Agent startup MongoDB commit outcome unknown"@;
    let deadline = text@ == "Agent startup transaction timed out"@;
    match result {
        UnavailableDetail::DiscoveryDeadline => discovery_deadline,
        UnavailableDetail::OwnedAgentDiscoveryDeadline => owned_discovery,
        UnavailableDetail::StartupWriteConflict => write_conflict,
        UnavailableDetail::StartupTransientAbort => transient,
        UnavailableDetail::StartupUnknownCommit => unknown,
        UnavailableDetail::StartupDeadline => deadline,
        UnavailableDetail::Suppressed => !(discovery_deadline || owned_discovery || write_conflict || transient || unknown || deadline),
        _ => false,
    }
}
pub open spec fn ownership_detail_rule(acquiring: bool, handoff: bool, text: &str, result: UnavailableDetail) -> bool {
    let deadline = (acquiring || handoff) && text@ == "ownership operation exceeded its deadline"@;
    let unconfirmed = handoff && text@ == "receiving runtime revocation failed"@;
    match result {
        UnavailableDetail::OwnershipDeadline => deadline,
        UnavailableDetail::ReceiverRevocationUnconfirmed => unconfirmed,
        UnavailableDetail::Suppressed => !deadline && !unconfirmed,
        _ => false,
    }
}
pub open spec fn hold_sample_reason_rule(reason: &str, result: Option<HoldSampleReason>) -> bool {
    match result {
        Some(HoldSampleReason::Unavailable) => reason@ == "unavailable"@,
        Some(HoldSampleReason::Raced) => reason@ == "raced"@,
        Some(HoldSampleReason::Cancelled) => reason@ == "cancelled"@,
        Some(HoldSampleReason::Deadline) => reason@ == "deadline"@,
        Some(HoldSampleReason::Corrupt) => reason@ == "corrupt"@,
        Some(HoldSampleReason::Conflict) => reason@ == "conflict"@,
        Some(HoldSampleReason::Refused) => reason@ == "refused"@,
        None => reason@ != "unavailable"@ && reason@ != "raced"@ && reason@ != "cancelled"@ && reason@ != "deadline"@
            && reason@ != "corrupt"@ && reason@ != "conflict"@ && reason@ != "refused"@,
    }
}
pub open spec fn agent_maintenance_rule(stopping: bool, deleting: bool, result: bool) -> bool {
    result == (stopping || deleting)
}
pub open spec fn sandbox_interactive_rule(provisioning: bool, reviving: bool, result: bool) -> bool {
    result == (provisioning || reviving)
}
pub open spec fn schedule_outcome_rule(outcome: Option<ScheduleOutcome>, pacing_hold: bool, result: &str) -> bool {
    match outcome {
        Some(ScheduleOutcome::Idle) => if pacing_hold { result@ == "pacing_hold"@ } else { result@ == "idle"@ },
        Some(ScheduleOutcome::Completed) => result@ == "completed"@,
        Some(ScheduleOutcome::RediscoverDueWait) => result@ == "rediscover_due_wait"@,
        Some(ScheduleOutcome::WorkspaceWaitRetrySuperseded) => result@ == "workspace_wait_retry_superseded"@,
        None => result@ == "error"@,
    }
}
pub open spec fn store_outcome_rule(success: bool, unavailable: bool, corrupt: bool, conflict: bool, result: DiagnosticOutcome) -> bool {
    match result {
        DiagnosticOutcome::Complete => success,
        DiagnosticOutcome::Unavailable => !success && unavailable,
        DiagnosticOutcome::Corrupt => !success && !unavailable && corrupt,
        DiagnosticOutcome::Conflict => !success && !unavailable && !corrupt && conflict,
        DiagnosticOutcome::Refused => !success && !unavailable && !corrupt && !conflict,
    }
}
pub open spec fn loss_label_rule(kind: LossKind, result: &str) -> bool {
    (kind is RecoveryScheduled && result@ == "recovery_scheduled"@)
        || (kind is Failed && result@ == "failed"@)
        || (kind is Superseded && result@ == "superseded"@)
        || (kind is NotEligible && result@ == "not_eligible"@)
        || (kind is Error && result@ == "error"@)
}
pub open spec fn hold_contribution_rule(refers_to_target: bool, owned: bool, eligible: bool, result: HoldContribution) -> bool {
    match result {
        HoldContribution::Unrelated => !refers_to_target,
        HoldContribution::Matching => refers_to_target && owned && eligible,
        HoldContribution::Reject => refers_to_target && (!owned || !eligible),
    }
}
pub open spec fn terminated_diagnostic_rule(panic: bool, result: (bool,bool)) -> bool {
    if panic { result == (true, true) } else { result == (false, false) }
}

pub open spec fn retry_publication_rule(parked: bool, result: (&str, bool)) -> bool {
    result.1 == parked
        && (parked ==> result.0@ == "true"@)
        && (!parked ==> result.0@ == "false"@)
}
}
