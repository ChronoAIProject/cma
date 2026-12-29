//! Pure qualification rules at the funding port boundary.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("funding_rules_spec.rs");

// Rule — A reserved incarnation takes precedence over the attached incarnation, followed by the positive historical generation floor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_generation_rule(reserved, bound, high_water, result)))]
pub fn funding_generation(reserved: Option<u64>, bound: Option<u64>, high_water: u64) -> u64 {
    match (reserved, bound) {
        (Some(generation), _) | (None, Some(generation)) => generation,
        (None, None) => high_water.max(1),
    }
}

// Rule — The funding record is scoped to the exact owner and Sandbox.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_subject_rule(owner, sandbox, observed_owner, observed_sandbox, result)))]
pub fn funding_subject(
    owner: &str,
    sandbox: &str,
    observed_owner: &str,
    observed_sandbox: &str,
) -> bool {
    owner == observed_owner && sandbox == observed_sandbox
}

// Rule — A deadline or pause must address the funded generation, and an attached legacy binding is ambiguous when a new reservation exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_runtime_rule(funded, target, binding, reservation, result)))]
pub fn funding_runtime(
    funded: u64,
    target: u64,
    binding: Option<Option<u64>>,
    reservation: bool,
) -> bool {
    if funded != target {
        return false;
    }
    match binding {
        Some(Some(bound)) => bound == target,
        Some(None) => !reservation,
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completion {
    Stale,
    Current,
    Conflict,
}

// Rule — A completion affects only its recorded funding generation; an ambiguous or future completion is a conflict and an older one is a no-op.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_completion_rule(funded, binding, reservation, fallback, result)))]
pub fn funding_completion(
    funded: u64,
    binding: Option<Option<u64>>,
    reservation: bool,
    fallback: u64,
) -> Completion {
    let completed = match binding {
        Some(Some(generation)) => generation,
        Some(None) if reservation => return Completion::Conflict,
        _ => fallback,
    };
    if completed < funded {
        Completion::Stale
    } else if completed == funded {
        Completion::Current
    } else {
        Completion::Conflict
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingTerms<'a> {
    pub request: &'a str,
    pub quote: &'a str,
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ReceiptTerms<'a> {
    pub identity: FundingTerms<'a>,
    pub window: &'a str,
    pub from: u64,
    pub until: u64,
}

// Rule — The exact persisted request has a positive, bounded receipt interval; the predecessor may never overlap and intervals must be contiguous within one runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_receipt_rule(request, seconds, receipt, allocation_matches, predecessor, result)))]
pub fn funding_receipt(
    request: FundingTerms<'_>,
    seconds: u64,
    receipt: ReceiptTerms<'_>,
    allocation_matches: bool,
    predecessor: Option<(u64, u64)>,
) -> bool {
    if receipt.identity.request != request.request
        || receipt.identity.quote != request.quote
        || receipt.identity.owner != request.owner
        || receipt.identity.sandbox != request.sandbox
        || receipt.identity.generation != request.generation
        || !allocation_matches
        || receipt.window.is_empty()
    {
        return false;
    }
    let duration = match receipt.until.checked_sub(receipt.from) {
        Some(duration) => duration,
        None => return false,
    };
    if duration == 0 || duration > seconds {
        return false;
    }
    match predecessor {
        Some((generation, until)) => {
            receipt.from >= until && (generation != request.generation || receipt.from == until)
        }
        None => true,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GenerationAdvance {
    Current,
    Overflow,
    NonConsecutive,
    Retained,
    Advance,
}

// Rule — A changed funded generation may advance by one only when no live coverage or retained receipt remains.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_advance_rule(current, target, live_coverage, retained, result)))]
pub fn funding_advance(
    current: u64,
    target: u64,
    live_coverage: bool,
    retained: bool,
) -> GenerationAdvance {
    if target == current {
        return GenerationAdvance::Current;
    }
    match current.checked_add(1) {
        None => GenerationAdvance::Overflow,
        Some(next) if next != target => GenerationAdvance::NonConsecutive,
        Some(_) if live_coverage || retained => GenerationAdvance::Retained,
        Some(_) => GenerationAdvance::Advance,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CurrentCoverage {
    AllocationExceeded,
    Expired,
    Sufficient,
    Renew,
}

// Rule — The confirmed window must cover the requested resources, remain live, and renew at the inclusive thirty-second margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_current_rule(allocation_fits, until, now, result)))]
pub fn funding_current(allocation_fits: bool, until: u64, now: u64) -> CurrentCoverage {
    if !allocation_fits {
        CurrentCoverage::AllocationExceeded
    } else if until <= now {
        CurrentCoverage::Expired
    } else if until > now.saturating_add(30) {
        CurrentCoverage::Sufficient
    } else {
        CurrentCoverage::Renew
    }
}

// Rule — CPU, memory and disk observations must all be within the corresponding confirmed limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_capacity_rule(request, covered, result)))]
pub fn funding_capacity(request: (u32, u32, u32), covered: (u32, u32, u32)) -> bool {
    request.0 <= covered.0 && request.1 <= covered.1 && request.2 <= covered.2
}

// Rule — The coverage interval must already have begun and extend strictly beyond the two-second safety margin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_live_rule(from, until, now, result)))]
pub fn funding_live(from: u64, until: u64, now: u64) -> bool {
    from <= now && until > now.saturating_add(2)
}

// Rule — A quote is admissible only for the exact subject and allocation before its exclusive acceptance cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_quote_rule(subject_matches, allocation_matches, accept_before, now, result)))]
pub fn funding_quote(
    subject_matches: bool,
    allocation_matches: bool,
    accept_before: u64,
    now: u64,
) -> bool {
    subject_matches && allocation_matches && now < accept_before
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct AdmissionFacts {
    pub subject_matches: bool,
    pub unbilled_generation: Option<u64>,
    pub stopped: bool,
    pub current_generation: u64,
    pub target_generation: u64,
    pub retry_at: u64,
    pub now: u64,
    pub has_error: bool,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionDecision {
    Foreign,
    Unbilled,
    Stopped,
    RetryScheduled,
    Fund,
}

// Rule — Foreign subjects are refused first, existing cohort exclusions remain unbilled, and stopped compute or a scheduled failure cannot enter funding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_admission_rule(facts, result)))]
pub fn funding_admission(facts: AdmissionFacts) -> AdmissionDecision {
    if !facts.subject_matches {
        AdmissionDecision::Foreign
    } else if facts.unbilled_generation == Some(facts.target_generation) {
        AdmissionDecision::Unbilled
    } else if facts.stopped && facts.current_generation == facts.target_generation {
        AdmissionDecision::Stopped
    } else if facts.retry_at > facts.now && facts.has_error {
        AdmissionDecision::RetryScheduled
    } else {
        AdmissionDecision::Fund
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct EvidenceFacts {
    pub started_at: u64,
    pub ended_at: u64,
    pub covered_from: u64,
    pub covered_until: u64,
    pub observed_until: u64,
    pub previous_end: Option<u64>,
    pub now: u64,
    pub allocation_fits: bool,
    pub selected: usize,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceStep {
    Earlier,
    Later,
    Future,
    GapOrOverlap,
    OverAllocation,
    TooMany,
    Include { end: u64, complete: bool },
}

// Rule — After identity and arithmetic validation, evidence must attest the ordered contiguous window, with no future observation, positive unfunded portion, or more than 1024 selected intervals.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_step_rule(facts, result)))]
pub fn evidence_step(facts: EvidenceFacts) -> EvidenceStep {
    if facts.ended_at < facts.covered_from {
        return EvidenceStep::Earlier;
    }
    if facts.started_at >= facts.covered_until {
        return EvidenceStep::Later;
    }
    if facts.ended_at > facts.now {
        return EvidenceStep::Future;
    }
    if (facts.previous_end.is_some() && facts.previous_end != Some(facts.started_at))
        || facts.started_at.max(facts.covered_from) != facts.observed_until
    {
        return EvidenceStep::GapOrOverlap;
    }
    let end = facts.ended_at.min(facts.covered_until);
    if end > facts.observed_until && !facts.allocation_fits {
        return EvidenceStep::OverAllocation;
    }
    if facts.selected >= 1024 {
        return EvidenceStep::TooMany;
    }
    EvidenceStep::Include {
        end,
        complete: end == facts.covered_until,
    }
}

// Rule — A missing receipt retry waits at least sixty seconds or the provider delay, with its persisted timestamp bounded to the signed store's maximum.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_retry_rule(now, delay, result)))]
pub fn missing_retry(now: u64, delay: u64) -> u64 {
    now.saturating_add(delay.max(60)).min(i64::MAX as u64)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub operation: &'a str,
    pub request: &'a str,
    pub quote: &'a str,
    pub previous: Option<&'a str>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PredecessorIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub request: &'a str,
    pub window: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuoteIdentity<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub quote: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PendingAuthority<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub generation: u64,
    pub operation: &'a str,
    pub predecessor: Option<PredecessorIdentity<'a>>,
    pub quote: Option<QuoteIdentity<'a>>,
}

// Rule — Missing-Sandbox recovery may look up only the exact durable request, with the same subject, generation, operation, retained predecessor and quote, and distinct nonempty request identity.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pending_authority_rule(request, authority, result)))]
pub fn pending_authority(request: PendingIdentity<'_>, authority: PendingAuthority<'_>) -> bool {
    if request.owner != authority.owner
        || request.sandbox != authority.sandbox
        || request.generation != authority.generation
        || request.operation != authority.operation
        || request.request.is_empty()
        || request.operation.is_empty()
        || request.quote.is_empty()
    {
        return false;
    }
    match (request.previous, authority.predecessor) {
        (None, None) => {}
        (Some(expected), Some(previous))
            if expected == previous.window
                && previous.owner == authority.owner
                && previous.sandbox == authority.sandbox
                && previous.generation <= authority.generation
                && previous.request != request.request => {}
        _ => return false,
    }
    match authority.quote {
        Some(quote) => {
            quote.quote == request.quote
                && quote.owner == authority.owner
                && quote.sandbox == authority.sandbox
        }
        None => false,
    }
}

// Rule — A newly confirmed receipt must correspond to the pending request and cannot repeat either the current window or any retained request/window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures new_receipt_rule(pending_matches, current_duplicate, retained_duplicate, result)))]
pub fn new_receipt(
    pending_matches: bool,
    current_duplicate: bool,
    retained_duplicate: bool,
) -> bool {
    pending_matches && !current_duplicate && !retained_duplicate
}

// Rule — The first confirmed window in a generation records its actual start; a renewal within the same generation preserves the existing coverage start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures coverage_start_rule(previous_generation, generation, existing_start, receipt_start, result)))]
pub fn coverage_start(
    previous_generation: Option<u64>,
    generation: u64,
    existing_start: u64,
    receipt_start: u64,
) -> u64 {
    if previous_generation == Some(generation) {
        existing_start
    } else {
        receipt_start
    }
}

// Rule — A receipt authorizes only its exact subject and runtime generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures receipt_runtime_rule(subject_matches, receipt_generation, runtime_generation, result)))]
pub fn receipt_runtime(
    subject_matches: bool,
    receipt_generation: u64,
    runtime_generation: u64,
) -> bool {
    subject_matches && receipt_generation == runtime_generation
}

// Rule — The next distinct reservation slot is exactly one above its persisted predecessor, with overflow refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_slot_rule(current, result)))]
pub fn reservation_slot(current: u64) -> Option<u64> {
    current.checked_add(1)
}

// Rule — Existing records without an original fence derive reservation keys from the already-persisted operation identity at fence one. A recorded fence selects the original admission source.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_authority_rule(source, fence, legacy_operation, result)))]
pub fn reservation_authority<'a>(
    source: &'a str,
    fence: Option<u64>,
    legacy_operation: &'a str,
) -> (&'a str, u64) {
    match fence {
        Some(fence) => (source, fence),
        None => (legacy_operation, 1),
    }
}
