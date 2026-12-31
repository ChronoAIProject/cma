//! Pure qualification rules at the funding port boundary.

use crate::funding::FundingError;
use cma_sandbox_domain::status::SandboxStatus;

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
#[derive(Clone, Copy)]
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
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_receipt_rule(request, seconds, receipt, requested, observed, predecessor, result)))]
pub fn funding_receipt(
    request: FundingTerms<'_>,
    seconds: u64,
    receipt: ReceiptTerms<'_>,
    requested: (bool, u32, u32, u32),
    observed: (bool, u32, u32, u32),
    predecessor: Option<(u64, u64)>,
) -> bool {
    if receipt.identity.request != request.request
        || receipt.identity.quote != request.quote
        || receipt.identity.owner != request.owner
        || receipt.identity.sandbox != request.sandbox
        || receipt.identity.generation != request.generation
        || requested != observed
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FundingRequestState<'a> {
    pub terms: FundingTerms<'a>,
    pub operation: &'a str,
    pub previous: Option<&'a str>,
    pub seconds: u64,
    pub allocation: (bool, u32, u32, u32),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FundingReceiptKey<'a> {
    pub request: &'a str,
    pub window: &'a str,
}

// Rule — A newly confirmed receipt must correspond to the exact pending request and cannot repeat the current window or any retained request or window.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted => ensures new_receipt_rule(pending, request, current, retained, receipt, accepted)))]
pub fn new_receipt(
    pending: Option<FundingRequestState<'_>>,
    request: FundingRequestState<'_>,
    current: Option<&str>,
    retained: &[FundingReceiptKey<'_>],
    receipt: FundingReceiptKey<'_>,
) -> bool {
    let Some(pending) = pending else {
        return false;
    };
    let same_predecessor = match (pending.previous, request.previous) {
        (None, None) => true,
        (Some(left), Some(right)) => left == right,
        _ => false,
    };
    if pending.terms.request != request.terms.request
        || pending.terms.quote != request.terms.quote
        || pending.terms.owner != request.terms.owner
        || pending.terms.sandbox != request.terms.sandbox
        || pending.terms.generation != request.terms.generation
        || pending.operation != request.operation
        || !same_predecessor
        || pending.seconds != request.seconds
        || pending.allocation != request.allocation
    {
        return false;
    }
    if let Some(current_window) = current {
        if current_window == receipt.window {
            return false;
        }
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= retained.len(),
        same_funding_request(pending, request),
        current.is_none() || current.unwrap()@ != receipt.window@,
        forall|i: int| 0 <= i < index ==> !receipt_key_collision(#[trigger] retained@[i], receipt),
        decreases retained.len() - index,
    ))]
    while index < retained.len() {
        let key = &retained[index];
        if key.request == receipt.request || key.window == receipt.window {
            return false;
        }
        index += 1;
    }
    true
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

// Rule — Conflict is a no-op. Other failures increment attempts, preserve the provider delay if supplied and otherwise wait on the bounded retry schedule with 0..=2 seconds jitter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures failure_retry_rule(conflict, attempts, rate_limit, jitter_seed, now, result)))]
pub fn failure_retry(
    conflict: bool,
    attempts: u32,
    rate_limit: Option<u64>,
    jitter_seed: u64,
    now: u64,
) -> Option<(u32, u64)> {
    if conflict {
        return None;
    }
    let attempts = attempts.saturating_add(1);
    let delay = match rate_limit {
        Some(delay) => delay,
        None => {
            let base = match attempts {
                1 => 2,
                2 => 4,
                3 => 8,
                4 => 16,
                5 => 32,
                _ => 60,
            };
            base + jitter_seed % 3
        }
    };
    Some((attempts, now.saturating_add(delay)))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub struct SweepAllocation {
    pub running: bool,
    pub cpu_millis: u32,
    pub memory_mib: u32,
    pub disk_gib: u32,
    pub replacement_pending: bool,
    pub should_fund: bool,
}

// Rule — A sweep retains the disk quantity but cannot fund compute for a stopped or non-running runtime, nor fund any allocation for a replacement generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_allocation_rule(generation, funded, status, stopped, running, cpu, memory, disk, result)))]
#[allow(clippy::too_many_arguments)]
pub fn sweep_allocation(
    generation: u64,
    funded: u64,
    status: SandboxStatus,
    stopped: bool,
    running: bool,
    cpu: u32,
    memory: u32,
    disk: u32,
) -> SweepAllocation {
    let replacement_pending = generation != funded
        || matches!(status, SandboxStatus::Reviving | SandboxStatus::Rotating);
    let running = !stopped && running;
    SweepAllocation {
        running,
        cpu_millis: if running { cpu } else { 0 },
        memory_mib: if running { memory } else { 0 },
        disk_gib: disk,
        replacement_pending,
        should_fund: !replacement_pending && (running || disk > 0),
    }
}

// Rule — Only a still-bound, non-replaced and non-stopped runtime with live coverage receives a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures sweep_deadline_rule(replacing, bound, stopped, covered_until, now, result)))]
pub fn sweep_deadline(
    replacing: bool,
    bound: bool,
    stopped: bool,
    covered_until: u64,
    now: u64,
) -> bool {
    !replacing && bound && !stopped && covered_until > now
}

// Rule — A backlog of 32 or more retained evidence windows refuses a new reservation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_backlog_rule(windows, result)))]
pub fn evidence_backlog(windows: usize) -> bool {
    windows >= 32
}

// Rule — Requote when no current window or persisted quote supplies the necessary facts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures requote_rule(quote, current, result)))]
pub fn requote(quote: bool, current: bool) -> bool {
    !quote || !current
}

// Rule — Provider exclusion may admit an unbilled generation only before any retained or pending funding history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures unbilled_admission_rule(current, pending, windows, result)))]
pub fn unbilled_admission(current: bool, pending: bool, windows: usize) -> bool {
    !current && !pending && windows == 0
}

// Rule — Every retained event must identify this exact owner, Sandbox and expected next revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures evidence_header_rule(expected, observed, sandbox, owner, event_sandbox, event_owner, result)))]
pub fn evidence_header(
    expected: Option<u64>,
    observed: u64,
    sandbox: &str,
    owner: &str,
    event_sandbox: &str,
    event_owner: &str,
) -> bool {
    expected == Some(observed) && sandbox == event_sandbox && owner == event_owner
}

// Rule — Only history ending strictly before the initial coverage may be scanned without advancing the acknowledged evidence cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures pre_enrollment_scan_rule(acknowledged, ended_at, covered_from, result)))]
pub fn pre_enrollment_scan(acknowledged: u64, ended_at: u64, covered_from: u64) -> bool {
    acknowledged == 0 && ended_at < covered_from
}

// Rule — A window acknowledgement includes only complete intervals ending by its exclusive cutoff; the straddling interval remains available for the next window.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures acknowledged_interval_rule(ended_at, covered_until, result)))]
pub fn acknowledged_interval(ended_at: u64, covered_until: u64) -> bool {
    ended_at <= covered_until
}

// Rule — Recovery may extend the retry timestamp only under the original durable revision fence and never shorten an existing delay.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_retry_extension_rule(observed, current, due, new_due, result)))]
pub fn missing_retry_extension(observed: u64, current: u64, due: u64, new_due: u64) -> Option<u64> {
    if observed != current {
        None
    } else {
        Some(due.max(new_due))
    }
}

// Rule — Purge remains unresolved while any retained evidence or pending reservation exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures missing_unresolved_rule(windows, pending, result)))]
pub fn missing_unresolved(windows: usize, pending: bool) -> bool {
    windows != 0 || pending
}

// Rule — Elapsed usage is exact and refuses observations ending before their start.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures elapsed_usage_rule(started_at, ended_at, result)))]
pub fn elapsed_usage(started_at: u64, ended_at: u64) -> Option<u64> {
    ended_at.checked_sub(started_at)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingGenerationSeed<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub operation_prefix: &'a str,
    pub operation_suffix: &'a str,
    pub fence: u64,
    pub generation: u64,
    pub slot: u64,
}

// Rule — Key a generation by its exact subject and requested generation. A retained lease supplies the operation and originating fence. A lease-free Sandbox uses its initial operation and fence one. Each new generation starts at slot zero.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_generation_seed_rule(sandbox, owner, lease, generation, result)))]
pub fn funding_generation_seed<'a>(
    sandbox: &'a str,
    owner: &'a str,
    lease: Option<(&'a str, u64)>,
    generation: u64,
) -> FundingGenerationSeed<'a> {
    let (operation_prefix, operation_suffix, fence) = match lease {
        Some((operation, fence)) => (operation, "", fence),
        None => (sandbox, ":initial", 1),
    };
    FundingGenerationSeed {
        sandbox,
        owner,
        operation_prefix,
        operation_suffix,
        fence,
        generation,
        slot: 0,
    }
}

// Rule — The funding ceiling is the running profile capacity plus the actual Home size, with zero disk when no Home is retained.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures maximum_funding_allocation_rule(cpu, memory, home, result)))]
pub fn maximum_funding_allocation(
    cpu: u32,
    memory: u32,
    home: Option<u32>,
) -> (bool, u32, u32, u32) {
    (true, cpu, memory, home.unwrap_or(0))
}

// Rule — An excluded generation resets. Report whether the retained record meets its debug invariant for absent funded history.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_reset_rule(unbilled, current, pending, windows, result)))]
pub fn funding_reset(
    unbilled: Option<u64>,
    current: bool,
    pending: bool,
    windows: usize,
) -> Option<bool> {
    match unbilled {
        Some(_) => Some(unbilled_admission(current, pending, windows)),
        None => None,
    }
}

// Rule — Compare the actual current cutoff to admission time and retain prior evidence across generation changes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_observed_advance_rule(current, target, cutoff, now, windows, result)))]
pub fn funding_observed_advance(
    current: u64,
    target: u64,
    cutoff: Option<u64>,
    now: u64,
    windows: usize,
) -> GenerationAdvance {
    let live = match cutoff {
        Some(until) => now < until,
        None => false,
    };
    funding_advance(current, target, live, windows != 0)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct CurrentFundingWindow {
    pub generation: u64,
    pub until: u64,
    pub capacity: (u32, u32, u32),
}

// Rule — A window applies to its own generation only. Allocation refusal precedes expiry and renewal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_observed_current_rule(target, request, observed, now, result)))]
pub fn funding_observed_current(
    target: u64,
    request: (u32, u32, u32),
    observed: Option<CurrentFundingWindow>,
    now: u64,
) -> Option<CurrentCoverage> {
    let observed = observed?;
    if observed.generation != target {
        return None;
    }
    let allocation_fits = funding_capacity(request, observed.capacity);
    Some(funding_current(allocation_fits, observed.until, now))
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct QuoteSubject<'a> {
    pub owner: &'a str,
    pub sandbox: &'a str,
    pub allocation: (bool, u32, u32, u32),
}

// Rule — Match the exact original subject and all four quoted allocation fields before the exclusive quote cutoff.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_observed_quote_rule(request, quoted, accept_before, now, result)))]
pub fn funding_observed_quote(
    request: QuoteSubject<'_>,
    quoted: QuoteSubject<'_>,
    accept_before: u64,
    now: u64,
) -> bool {
    let subject_matches =
        funding_subject(request.owner, request.sandbox, quoted.owner, quoted.sandbox);
    let allocation_matches = request.allocation.0 == quoted.allocation.0
        && request.allocation.1 == quoted.allocation.1
        && request.allocation.2 == quoted.allocation.2
        && request.allocation.3 == quoted.allocation.3;
    funding_quote(subject_matches, allocation_matches, accept_before, now)
}

// Rule — Stagger retries by the sum of every operation identity byte in a 64-bit counter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_operation_seed_rule(operation, result)))]
pub fn funding_operation_seed(operation: &[u8]) -> u64 {
    let mut total = 0u128;
    let mut cursor = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= cursor <= operation.len(),
        total as int == funding_byte_sum(operation@.take(cursor as int)),
        total as int <= (cursor as int) * 255,
        decreases operation.len() - cursor,
    ))]
    while cursor < operation.len() {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            let prefix = operation@.take(cursor as int + 1);
            assert(prefix.drop_last() =~= operation@.take(cursor as int));
            assert(prefix.last() == operation@[cursor as int]);
            reveal_with_fuel(funding_byte_sum, 2);
        }
        total += u128::from(operation[cursor]);
        cursor += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(operation@.take(cursor as int) =~= operation@); }
    (total % (u64::MAX as u128 + 1)) as u64
}

// Rule — A conflict skips retry publication. Rate limits keep the exact supplied delay. All other failures use the full persisted operation identity to stagger the next attempt.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_provider_failure_retry_rule(cause, operation, attempts, now, result)))]
pub fn funding_provider_failure_retry(
    cause: &FundingError,
    operation: &[u8],
    attempts: u32,
    now: u64,
) -> Option<(u32, u64)> {
    match cause {
        FundingError::Conflict => None,
        FundingError::RateLimited(seconds) => {
            failure_retry(false, attempts, Some(*seconds), 0, now)
        }
        _ => failure_retry(
            false,
            attempts,
            None,
            funding_operation_seed(operation),
            now,
        ),
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MissingSandboxReconciliation {
    pub stopped: bool,
    pub retained_disk_gib: u32,
    pub retry_at: u64,
}

// Rule — A missing Sandbox cannot retain active compute or disk. Check again after sixty seconds, saturating at the timestamp limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_missing_sandbox_rule(now, result)))]
pub fn reconcile_missing_sandbox(now: u64) -> MissingSandboxReconciliation {
    MissingSandboxReconciliation {
        stopped: true,
        retained_disk_gib: 0,
        retry_at: now.saturating_add(60),
    }
}

// Rule — Failed lookup always advances the saturated attempt count. Only a rate limit substitutes the bounded retry timestamp.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_missing_lookup_rule(cause, attempts, retry_at, now, result)))]
pub fn missing_lookup_failure(
    cause: &FundingError,
    attempts: u32,
    retry_at: u64,
    now: u64,
) -> (u32, u64) {
    let scheduled = match cause {
        FundingError::RateLimited(delay) => missing_retry(now, *delay),
        _ => retry_at,
    };
    (attempts.saturating_add(1), scheduled)
}

// Rule — An evidence scan begins after both the acknowledged and the pre-enrollment cursors.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_scan_cursor_rule(acknowledged, scanned, result)))]
pub fn funding_scan_cursor(acknowledged: u64, scanned: u64) -> u64 {
    acknowledged.max(scanned)
}

// Rule — A history row must be strictly later than the effective evidence cursor.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_scan_row_rule(cursor, revision, result)))]
pub fn funding_scan_row(cursor: u64, revision: u64) -> bool {
    revision > cursor
}

// Rule — Use the revision of the last interval ending by the coverage cutoff, or preserve the acknowledged cursor when no interval fits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_ack_cursor_rule(intervals, limit, previous, result)))]
pub fn funding_ack_cursor(intervals: &[(u64, u64)], limit: u64, previous: u64) -> u64 {
    let mut position = intervals.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= position <= intervals.len(),
        forall|i: int| position <= i < intervals.len() ==> (#[trigger] intervals@[i]).1 > limit,
        decreases position,
    ))]
    while position > 0 {
        position -= 1;
        let (revision, ended) = intervals[position];
        if acknowledged_interval(ended, limit) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let selected = position as int;
                assert((intervals@[selected]).1 <= limit);
                assert(forall|later: int| selected < later < intervals@.len()
                    ==> (#[trigger] intervals@[later]).1 > limit);
            }
            return revision;
        }
    }
    previous
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingHistoryRow<'a> {
    pub revision: u64,
    pub ended_at: u64,
    pub sandbox: &'a str,
    pub owner: &'a str,
}

// Rule — Before any acknowledged evidence, scan exactly the leading rows ending before coverage. All scanned rows must have the exact subject and consecutive revision. A gap, foreign row, or overflow refuses the whole scan.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_history_prefix_rule(acknowledged, after, covered_from, sandbox, owner, rows, result)))]
pub fn funding_history_prefix(
    acknowledged: u64,
    after: u64,
    covered_from: u64,
    sandbox: &str,
    owner: &str,
    rows: &[FundingHistoryRow<'_>],
) -> Option<u64> {
    if acknowledged != 0 {
        return Some(after);
    }
    let mut index = 0;
    let mut cursor = after;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        acknowledged == 0,
        0 <= index <= rows.len(),
        cursor as int == after as int + index as int,
        forall|i: int| 0 <= i < index ==> funding_history_row(
            #[trigger] rows@[i], covered_from, sandbox, owner, after as int + i + 1),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        if !pre_enrollment_scan(acknowledged, row.ended_at, covered_from) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(rows@[index as int].ended_at >= covered_from);
            }
            return Some(cursor);
        }
        if !evidence_header(
            cursor.checked_add(1),
            row.revision,
            sandbox,
            owner,
            row.sandbox,
            row.owner,
        ) {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(forall|i: int| 0 <= i <= index ==> (#[trigger] rows@[i]).ended_at < covered_from);
                assert(!funding_history_row(rows@[index as int], covered_from, sandbox, owner,
                    after as int + index as int + 1));
            }
            return None;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(funding_history_row(rows@[index as int], covered_from, sandbox, owner,
                after as int + index as int + 1));
        }
        cursor = row.revision;
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(index == rows.len());
    }
    Some(cursor)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct FundingIntervalRow<'a> {
    pub identity: FundingHistoryRow<'a>,
    pub started_at: u64,
    pub capacity: (u32, u32, u32),
    pub measured_quantity: (u64, u64, u64, u64),
    pub calculated_quantity: Option<(u64, u64, u64, u64)>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct FundingIntervalBounds<'a> {
    pub sandbox: &'a str,
    pub owner: &'a str,
    pub from: u64,
    pub until: u64,
    pub now: u64,
    pub capacity: (u32, u32, u32),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FundingIntervalRefusal {
    RevisionOverflow,
    ForeignOrGap,
    Negative,
    Quantity,
    Future,
    GapOrOverlap,
    OverAllocation,
    TooMany,
}

// Rule — Walk retained ledger rows in revision order and admit the exact ordered intervals that complete the window. Return the first refusal, or no evidence if the rows end or pass the window before proving complete coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_interval_prefix_rule(rows, after, bounds, result)))]
pub fn funding_interval_prefix(
    rows: &[FundingIntervalRow<'_>],
    after: u64,
    bounds: FundingIntervalBounds<'_>,
) -> Result<Option<Vec<usize>>, FundingIntervalRefusal> {
    use FundingIntervalRefusal::*;
    if after == u64::MAX {
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(funding_interval_suffix, 2); }
        return Err(RevisionOverflow);
    }
    let mut cursor = after;
    let mut index = 0;
    let mut observed_until = bounds.from;
    let mut previous_end = None;
    let mut selected = Vec::new();
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { assert(selected@ =~= Seq::<usize>::empty()); }
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= index <= rows.len(),
        cursor < u64::MAX,
        funding_interval_suffix(rows@, bounds, after, 0, bounds.from, None, Seq::empty())
            == funding_interval_suffix(rows@, bounds, cursor, index as int, observed_until,
                previous_end, selected@),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = &rows[index];
        let previous_cursor = cursor;
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! { reveal_with_fuel(funding_interval_suffix, 2); }
        if !evidence_header(
            previous_cursor.checked_add(1),
            row.identity.revision,
            bounds.sandbox,
            bounds.owner,
            row.identity.sandbox,
            row.identity.owner,
        ) {
            return Err(ForeignOrGap);
        }
        cursor = row.identity.revision;
        if cursor.checked_add(1).is_none() {
            return Err(RevisionOverflow);
        }
        if elapsed_usage(row.started_at, row.identity.ended_at).is_none() {
            return Err(Negative);
        }
        if row.calculated_quantity != Some(row.measured_quantity) {
            return Err(Quantity);
        }
        match evidence_step(EvidenceFacts {
            started_at: row.started_at,
            ended_at: row.identity.ended_at,
            covered_from: bounds.from,
            covered_until: bounds.until,
            observed_until,
            previous_end,
            now: bounds.now,
            allocation_fits: funding_capacity(row.capacity, bounds.capacity),
            selected: selected.len(),
        }) {
            EvidenceStep::Earlier => {}
            EvidenceStep::Later => return Ok(None),
            EvidenceStep::Future => return Err(Future),
            EvidenceStep::GapOrOverlap => return Err(GapOrOverlap),
            EvidenceStep::OverAllocation => return Err(OverAllocation),
            EvidenceStep::TooMany => return Err(TooMany),
            EvidenceStep::Include { end, complete } => {
                selected.push(index);
                if complete {
                    return Ok(Some(selected));
                }
                observed_until = end;
                previous_end = Some(row.identity.ended_at);
            }
        }
        index += 1;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! { reveal_with_fuel(funding_interval_suffix, 2); }
    Ok(None)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FundingEvidenceAction {
    Wait,
    Freeze,
    AlreadyFrozen,
}

// Rule — Wait before the retained window ends. At the cutoff, send the frozen payload if present or freeze its complete ledger evidence first.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_evidence_action_rule(until, now, frozen, result)))]
pub fn funding_evidence_action(until: u64, now: u64, frozen: bool) -> FundingEvidenceAction {
    if until > now {
        FundingEvidenceAction::Wait
    } else if frozen {
        FundingEvidenceAction::AlreadyFrozen
    } else {
        FundingEvidenceAction::Freeze
    }
}

// Rule — A reconciliation sweep can run only for a billed generation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_sweep_due_rule(unbilled_generation, result)))]
pub fn funding_sweep_due(unbilled_generation: Option<u64>) -> bool {
    unbilled_generation.is_none()
}

// Rule — An evidence conflict stops the sweep. Other evidence failures record the error and retain confirmed coverage.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_continue_evidence_rule(failure, result)))]
pub fn funding_continue_evidence(failure: &FundingError) -> bool {
    !matches!(failure, FundingError::Conflict)
}

// Rule — After a successful sweep the next opportunity is five seconds later, capped at the timestamp ceiling.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_sweep_retry_rule(now, result)))]
pub fn funding_sweep_retry(now: u64) -> u64 {
    now.saturating_add(5)
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum ConfirmedFunding {
    Unbilled,
    Missing,
    Inspect { until: u64 },
}

// Rule — Only the exact admitted unbilled generation skips coverage. Otherwise the persisted receipt supplies its exact cutoff or the caller reports absence.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures confirmed_funding_rule(generation, unbilled, receipt, result)))]
pub fn confirmed_funding(
    generation: u64,
    unbilled: Option<u64>,
    receipt: Option<u64>,
) -> ConfirmedFunding {
    if unbilled == Some(generation) {
        ConfirmedFunding::Unbilled
    } else {
        match receipt {
            Some(until) => ConfirmedFunding::Inspect { until },
            None => ConfirmedFunding::Missing,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum FundingCoverageEffect {
    Expired,
    Current,
    PublishDeadline,
}

// Rule — Apply the live coverage margins at the sampled start plus elapsed time. Only an attached runtime receives a deadline.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_coverage_effect_rule(from, until, started, elapsed, attached, result)))]
pub fn funding_coverage_effect(
    from: u64,
    until: u64,
    started: u64,
    elapsed: u64,
    attached: bool,
) -> FundingCoverageEffect {
    if !funding_live(from, until, started.saturating_add(elapsed)) {
        FundingCoverageEffect::Expired
    } else if attached {
        FundingCoverageEffect::PublishDeadline
    } else {
        FundingCoverageEffect::Current
    }
}

// Rule — An exact current completion may mark stopped only for billed state.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_settle_rule(completion, unbilled, result)))]
pub fn funding_settle(completion: Completion, unbilled: Option<u64>) -> bool {
    matches!(completion, Completion::Current) && unbilled.is_none()
}

// Rule — Count only successful completed reconciliation attempts.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_count_completed_rule(completed, succeeded, result)))]
pub fn funding_count_completed(completed: usize, succeeded: bool) -> usize {
    if succeeded {
        completed.saturating_add(1)
    } else {
        completed
    }
}

// Rule — Checkpoint usage once when any funded window remains after pending receipt recovery.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures funding_checkpoint_rule(retained, result)))]
pub fn funding_checkpoint_required(retained: usize) -> bool {
    retained != 0
}
