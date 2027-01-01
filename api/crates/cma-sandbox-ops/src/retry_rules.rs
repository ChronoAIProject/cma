//! Bounded lifecycle retry and diagnostic decisions.
use crate::agent_worker::attempt_timing::ScheduleOutcome;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("retry_rules_spec.rs");

// Rule — Publishing a retry increases the stored attempt count by one, capped at u32::MAX.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reported_retry_attempts_rule(attempts, result)))]
pub fn reported_retry_attempts(attempts: u32) -> u32 {
    attempts.saturating_add(1)
}

// Rule — Deletion delay is the configured base doubled up to four times, capped at five minutes unless the base is already longer.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_delay_rule(base, attempts, result)))]
pub fn removal_delay_nanos(base: u128, attempts: u32) -> u128 {
    const CAP: u128 = 300_000_000_000;
    if base >= CAP {
        return base;
    }
    let factor: u128 = match attempts {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _ => 16,
    };
    (base * factor).min(CAP)
}

// Rule — Runtime holds keep the thirty-second minimum base and removal schedule, deletion keeps its configured removal schedule, other work keeps its base.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_minimum_rule(base, attempts, runtime_hold, deleting, result)))]
pub fn retry_minimum(base: u128, attempts: u32, runtime_hold: bool, deleting: bool) -> u128 {
    if runtime_hold {
        removal_delay_nanos(base.max(30_000_000_000), attempts)
    } else if deleting {
        removal_delay_nanos(base, attempts)
    } else {
        base
    }
}

// Rule — Enabling the retry policy may park work but cannot accelerate any existing floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures apply_retry_floor_rule(minimum, proposed, result)))]
pub fn apply_retry_floor(minimum: u128, proposed: Option<(u128, bool)>) -> (u128, bool) {
    match proposed {
        Some((delay, parked)) => (delay.max(minimum), parked),
        None => (minimum, false),
    }
}

// Rule — Retain the nanosecond remainder and narrow whole seconds with the existing unsigned conversion.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_duration_parts_rule(nanos, result)))]
pub fn retry_duration_parts(nanos: u128) -> (u64, u32) {
    (
        ((nanos / 1_000_000_000) % (u64::MAX as u128 + 1)) as u64,
        (nanos % 1_000_000_000) as u32,
    )
}

// Rule — Waiting for a parent is the sole waiting-class retryable worker failure.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures waiting_failure_rule(class, result)))]
pub fn waiting_failure(class: &str) -> bool {
    class == "agent_parent_not_ready"
}

// Rule — A retained manual update may pass a hold only for a raced revision change.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures manual_hold_rule(reason, revision_churn, result)))]
pub fn manual_hold(reason: &str, revision_churn: bool) -> bool {
    reason == "raced" && revision_churn
}

// Rule — Diagnostic IDs are nonempty, within the caller's byte limit, with no Unicode control characters.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures diagnostic_identity_rule(bytes, limit, control_free, result)))]
pub fn diagnostic_identity(bytes: usize, limit: usize, control_free: bool) -> bool {
    bytes != 0 && bytes <= limit && control_free
}

// Rule — A continuation may consume the retained workspace wait revision at most once.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_wait_retry_rule(prior, candidate, result)))]
pub fn workspace_wait_retry(prior: Option<u64>, candidate: u64) -> Option<u64> {
    if prior.is_none() {
        Some(candidate)
    } else {
        None
    }
}

// Rule — The first continuation is the sole reader of the recorded initial workspace-wait revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures workspace_wait_read_rule(revision, continuation, result)))]
pub fn workspace_wait_read(revision: Option<u64>, continuation: u8) -> Option<u64> {
    if continuation == 0 {
        revision
    } else {
        None
    }
}

// Rule — Diagnostic flags declare retained detail only when the code is an allowlisted detail, and suppression only for a suppression code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures detail_flags_rule(not_applicable, suppressed, result)))]
pub fn detail_flags(not_applicable: bool, suppressed: bool) -> (bool, bool) {
    (!not_applicable && !suppressed, suppressed)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnavailableDetail {
    DiscoveryDeadline,
    OwnedAgentDiscoveryDeadline,
    StartupWriteConflict,
    StartupTransientAbort,
    StartupUnknownCommit,
    StartupDeadline,
    OwnershipDeadline,
    ReceiverRevocationUnconfirmed,
    Suppressed,
}

// Rule — Only the exact owned discovery/startup strings are reported as structured store-unavailable details.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_detail_rule(discovery, text, result)))]
pub fn store_detail(discovery: bool, text: &str) -> UnavailableDetail {
    if discovery && text == crate::lifecycle_failure::DISCOVERY_DEADLINE {
        UnavailableDetail::DiscoveryDeadline
    } else if discovery && text == crate::lifecycle_failure::OWNED_AGENT_DISCOVERY_DEADLINE {
        UnavailableDetail::OwnedAgentDiscoveryDeadline
    } else if text == crate::lifecycle_failure::startup_codes::WRITE_CONFLICT {
        UnavailableDetail::StartupWriteConflict
    } else if text == crate::lifecycle_failure::startup_codes::TRANSIENT_ABORT {
        UnavailableDetail::StartupTransientAbort
    } else if text == crate::lifecycle_failure::startup_codes::UNKNOWN_COMMIT {
        UnavailableDetail::StartupUnknownCommit
    } else if text == crate::lifecycle_failure::startup_codes::DEADLINE {
        UnavailableDetail::StartupDeadline
    } else {
        UnavailableDetail::Suppressed
    }
}

// Rule — Ownership delay diagnostics require their exact source and constant, with revocation detail reserved for handoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures ownership_detail_rule(acquiring, handoff, text, result)))]
pub fn ownership_detail(acquiring: bool, handoff: bool, text: &str) -> UnavailableDetail {
    if (acquiring || handoff) && text == "ownership operation exceeded its deadline" {
        UnavailableDetail::OwnershipDeadline
    } else if handoff && text == "receiving runtime revocation failed" {
        UnavailableDetail::ReceiverRevocationUnconfirmed
    } else {
        UnavailableDetail::Suppressed
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldSampleReason {
    Unavailable,
    Raced,
    Cancelled,
    Deadline,
    Corrupt,
    Conflict,
    Refused,
}

// Rule — A sampled hold exposes only the seven recognized reason codes; other values are omitted and mark the sample truncated.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_sample_reason_rule(reason, result)))]
pub fn hold_sample_reason(reason: &str) -> Option<HoldSampleReason> {
    if reason == "unavailable" {
        Some(HoldSampleReason::Unavailable)
    } else if reason == "raced" {
        Some(HoldSampleReason::Raced)
    } else if reason == "cancelled" {
        Some(HoldSampleReason::Cancelled)
    } else if reason == "deadline" {
        Some(HoldSampleReason::Deadline)
    } else if reason == "corrupt" {
        Some(HoldSampleReason::Corrupt)
    } else if reason == "conflict" {
        Some(HoldSampleReason::Conflict)
    } else if reason == "refused" {
        Some(HoldSampleReason::Refused)
    } else {
        None
    }
}

// Rule — Agent maintenance consists of stopping and deleting; other Agent statuses remain interactive.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures agent_maintenance_rule(stopping, deleting, result)))]
pub const fn agent_maintenance(stopping: bool, deleting: bool) -> bool {
    stopping || deleting
}

// Rule — Sandbox provisioning and reviving are the sole interactive retry statuses.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sandbox_interactive_rule(provisioning, reviving, result)))]
pub const fn sandbox_interactive(provisioning: bool, reviving: bool) -> bool {
    provisioning || reviving
}

// Rule — A paced Idle records a pacing hold; every other scheduler result retains its closed outcome code.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures schedule_outcome_rule(outcome, pacing_hold, result)))]
pub fn schedule_outcome(outcome: Option<ScheduleOutcome>, pacing_hold: bool) -> &'static str {
    match outcome {
        Some(ScheduleOutcome::Idle) if pacing_hold => "pacing_hold",
        Some(ScheduleOutcome::Idle) => "idle",
        Some(ScheduleOutcome::Completed) => "completed",
        Some(ScheduleOutcome::RediscoverDueWait) => "rediscover_due_wait",
        Some(ScheduleOutcome::WorkspaceWaitRetrySuperseded) => "workspace_wait_retry_superseded",
        None => "error",
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticOutcome {
    Complete,
    Unavailable,
    Corrupt,
    Conflict,
    Refused,
}

// Rule — Store diagnostics classify success and exact error kinds without retaining source text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures store_outcome_rule(success, unavailable, corrupt, conflict, result)))]
pub fn store_outcome(
    success: bool,
    unavailable: bool,
    corrupt: bool,
    conflict: bool,
) -> DiagnosticOutcome {
    if success {
        DiagnosticOutcome::Complete
    } else if unavailable {
        DiagnosticOutcome::Unavailable
    } else if corrupt {
        DiagnosticOutcome::Corrupt
    } else if conflict {
        DiagnosticOutcome::Conflict
    } else {
        DiagnosticOutcome::Refused
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LossKind {
    RecoveryScheduled,
    Failed,
    Superseded,
    NotEligible,
    Error,
}

// Rule — A completed loss observation emits the closed result tag, or the generic error tag when the store returned an error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures loss_label_rule(kind, result)))]
pub fn loss_label(kind: LossKind) -> &'static str {
    match kind {
        LossKind::RecoveryScheduled => "recovery_scheduled",
        LossKind::Failed => "failed",
        LossKind::Superseded => "superseded",
        LossKind::NotEligible => "not_eligible",
        LossKind::Error => "error",
    }
}

/// How one retained hold contributes to exclusive ownership.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum HoldContribution {
    Unrelated,
    Matching,
    Reject,
}

// Rule — A foreign or ineligible hold referring to the target defeats exclusive own custody. Unrelated holds do not participate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hold_contribution_rule(refers_to_target, owned, eligible, result)))]
pub fn hold_contribution(refers_to_target: bool, owned: bool, eligible: bool) -> HoldContribution {
    if !refers_to_target {
        HoldContribution::Unrelated
    } else if owned && eligible {
        HoldContribution::Matching
    } else {
        HoldContribution::Reject
    }
}

// Rule — A panic records the panic cause and suppresses detail, while cancellation has no detail to report.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures terminated_diagnostic_rule(panic, result)))]
pub fn terminated_diagnostic(panic: bool) -> (bool, bool) {
    (panic, panic)
}

// Rule — A parked retry uses the true label and publishes the additional parking diagnostics.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retry_publication_rule(parked, result)))]
pub fn retry_publication(parked: bool) -> (&'static str, bool) {
    if parked {
        ("true", true)
    } else {
        ("false", false)
    }
}
