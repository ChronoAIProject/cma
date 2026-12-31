verus! {
pub open spec fn funding_generation_rule(reserved: Option<u64>, bound: Option<u64>, high_water: u64, result: u64) -> bool {
    (reserved.is_some() && reserved == Some(result))
    || (reserved.is_none() && bound.is_some() && bound == Some(result))
    || (reserved.is_none() && bound.is_none() && result >= 1 && result >= high_water
        && (result == high_water || result == 1))
}

pub open spec fn funding_subject_rule(owner: &str, sandbox: &str, observed_owner: &str, observed_sandbox: &str, result: bool) -> bool {
    result == (owner@ == observed_owner@ && sandbox@ == observed_sandbox@)
}

pub open spec fn funding_runtime_rule(funded: u64, target: u64, binding: Option<Option<u64>>, reservation: bool, result: bool) -> bool {
    result == (funded == target
        && (binding.is_none() || binding == Some(Some(funded)) || (!reservation && binding == Some(None))))
}

pub open spec fn funding_completion_rule(funded: u64, binding: Option<Option<u64>>, reservation: bool, fallback: u64, result: Completion) -> bool {
    let ambiguous = binding == Some(None) && reservation;
    let completed = if binding.is_some() && binding.unwrap().is_some() { binding.unwrap().unwrap() } else { fallback };
    match result {
        Completion::Stale => !ambiguous && completed < funded,
        Completion::Current => !ambiguous && completed == funded,
        Completion::Conflict => ambiguous || completed > funded,
    }
}

pub open spec fn funding_receipt_rule(request: FundingTerms, seconds: u64, receipt: ReceiptTerms, requested: (bool,u32,u32,u32), observed: (bool,u32,u32,u32), predecessor: Option<(u64,u64)>, result: bool) -> bool {
    let exact = request.request@ == receipt.identity.request@ && request.quote@ == receipt.identity.quote@
        && request.owner@ == receipt.identity.owner@ && request.sandbox@ == receipt.identity.sandbox@
        && request.generation == receipt.identity.generation && requested == observed && receipt.window@.len() > 0;
    let interval = receipt.from < receipt.until && receipt.until as int - receipt.from as int <= seconds;
    let follows = predecessor.is_none() || {
        let (generation, until) = predecessor.unwrap();
        receipt.from >= until && (generation == request.generation ==> receipt.from == until)
    };
    result == (exact && interval && follows)
}

pub open spec fn funding_advance_rule(current: u64, target: u64, live_coverage: bool, retained: bool, result: GenerationAdvance) -> bool {
    let consecutive = target as int == current as int + 1;
    match result {
        GenerationAdvance::Current => current == target,
        GenerationAdvance::Overflow => current != target && current == u64::MAX,
        GenerationAdvance::NonConsecutive => current != target && current < u64::MAX && !consecutive,
        GenerationAdvance::Retained => consecutive && (live_coverage || retained),
        GenerationAdvance::Advance => consecutive && !live_coverage && !retained,
    }
}

pub open spec fn funding_current_rule(allocation_fits: bool, until: u64, now: u64, result: CurrentCoverage) -> bool {
    let remaining = until as int - now as int;
    match result {
        CurrentCoverage::AllocationExceeded => !allocation_fits,
        CurrentCoverage::Expired => allocation_fits && remaining <= 0,
        CurrentCoverage::Sufficient => allocation_fits && remaining > 30,
        CurrentCoverage::Renew => allocation_fits && 0 < remaining <= 30,
    }
}

pub open spec fn funding_capacity_rule(request: (u32,u32,u32), covered: (u32,u32,u32), result: bool) -> bool {
    result == (request.0 <= covered.0 && request.1 <= covered.1 && request.2 <= covered.2)
}

pub open spec fn funding_live_rule(from: u64, until: u64, now: u64, result: bool) -> bool {
    result == (from <= now && until as int - now as int > 2)
}

pub open spec fn funding_quote_rule(subject_matches: bool, allocation_matches: bool, accept_before: u64, now: u64, result: bool) -> bool {
    result == (subject_matches && allocation_matches && now < accept_before)
}
}

verus! {
pub open spec fn funding_admission_rule(facts: AdmissionFacts, result: AdmissionDecision) -> bool {
    let excluded = facts.unbilled_generation == Some(facts.target_generation);
    let stopped = facts.stopped && facts.current_generation == facts.target_generation;
    let retry = facts.has_error && facts.retry_at > facts.now;
    match result {
        AdmissionDecision::Foreign => !facts.subject_matches,
        AdmissionDecision::Unbilled => facts.subject_matches && excluded,
        AdmissionDecision::Stopped => facts.subject_matches && !excluded && stopped,
        AdmissionDecision::RetryScheduled => facts.subject_matches && !excluded && !stopped && retry,
        AdmissionDecision::Fund => facts.subject_matches && !excluded && !stopped && !retry,
    }
}

pub open spec fn evidence_step_rule(facts: EvidenceFacts, result: EvidenceStep) -> bool {
    let earlier = facts.ended_at < facts.covered_from;
    let later = !earlier && facts.started_at >= facts.covered_until;
    let relevant = !earlier && !later;
    let past = facts.ended_at <= facts.now;
    let contiguous = (facts.previous_end.is_none() || facts.previous_end == Some(facts.started_at))
        && facts.observed_until >= facts.started_at && facts.observed_until >= facts.covered_from
        && (facts.observed_until == facts.started_at || facts.observed_until == facts.covered_from);
    let end = if facts.ended_at <= facts.covered_until { facts.ended_at } else { facts.covered_until };
    let allowed = end <= facts.observed_until || facts.allocation_fits;
    let space = facts.selected < 1024;
    match result {
        EvidenceStep::Earlier => earlier,
        EvidenceStep::Later => later,
        EvidenceStep::Future => relevant && !past,
        EvidenceStep::GapOrOverlap => relevant && past && !contiguous,
        EvidenceStep::OverAllocation => relevant && past && contiguous && !allowed,
        EvidenceStep::TooMany => relevant && past && contiguous && allowed && !space,
        EvidenceStep::Include { end: selected, complete } => relevant && past && contiguous && allowed && space
            && selected == end && complete == (end == facts.covered_until),
    }
}

pub open spec fn missing_retry_rule(now: u64, delay: u64, result: u64) -> bool {
    let requested = now as int + if delay < 60 { 60int } else { delay as int };
    result as int == if requested > i64::MAX as int { i64::MAX as int } else { requested }
}
}

verus! {
pub open spec fn pending_authority_rule(request: PendingIdentity, authority: PendingAuthority, result: bool) -> bool {
    let own_request = request.owner@ == authority.owner@ && request.sandbox@ == authority.sandbox@
        && request.generation == authority.generation && request.operation@ == authority.operation@
        && request.request@.len() > 0 && request.operation@.len() > 0 && request.quote@.len() > 0;
    let predecessor = (request.previous.is_none() && authority.predecessor.is_none())
        || (request.previous.is_some() && authority.predecessor.is_some() && {
            let previous = authority.predecessor.unwrap();
            request.previous.unwrap()@ == previous.window@ && previous.owner@ == authority.owner@
                && previous.sandbox@ == authority.sandbox@ && previous.generation <= authority.generation
                && previous.request@ != request.request@
        });
    let quote = authority.quote.is_some() && {
        let quote = authority.quote.unwrap();
        quote.quote@ == request.quote@ && quote.owner@ == authority.owner@ && quote.sandbox@ == authority.sandbox@
    };
    result == (own_request && predecessor && quote)
}
pub open spec fn same_funding_request(left: FundingRequestState<'_>, right: FundingRequestState<'_>) -> bool {
    &&& left.terms.request@ == right.terms.request@
    &&& left.terms.quote@ == right.terms.quote@
    &&& left.terms.owner@ == right.terms.owner@
    &&& left.terms.sandbox@ == right.terms.sandbox@
    &&& left.terms.generation == right.terms.generation
    &&& left.operation@ == right.operation@
    &&& left.previous.is_some() == right.previous.is_some()
    &&& (left.previous.is_some() ==> left.previous.unwrap()@ == right.previous.unwrap()@)
    &&& left.seconds == right.seconds
    &&& left.allocation == right.allocation
}
pub open spec fn receipt_key_collision(retained: FundingReceiptKey<'_>, observed: FundingReceiptKey<'_>) -> bool {
    retained.request@ == observed.request@ || retained.window@ == observed.window@
}
pub open spec fn new_receipt_rule(
    pending: Option<FundingRequestState<'_>>, request: FundingRequestState<'_>, current: Option<&str>,
    retained: &[FundingReceiptKey<'_>], receipt: FundingReceiptKey<'_>, accepted: bool,
) -> bool {
    accepted <==> (pending.is_some() && same_funding_request(pending.unwrap(), request)
        && (current.is_none() || current.unwrap()@ != receipt.window@)
        && (forall|index: int| 0 <= index < retained@.len() ==> !receipt_key_collision(#[trigger] retained@[index], receipt)))
}
pub open spec fn coverage_start_rule(previous_generation: Option<u64>, generation: u64, existing_start: u64, receipt_start: u64, result: u64) -> bool {
    (previous_generation == Some(generation) && result == existing_start)
        || (previous_generation != Some(generation) && result == receipt_start)
}
pub open spec fn receipt_runtime_rule(subject_matches: bool, receipt_generation: u64, runtime_generation: u64, result: bool) -> bool {
    result == (subject_matches && receipt_generation == runtime_generation)
}
pub open spec fn reservation_slot_rule(current: u64, result: Option<u64>) -> bool {
    (current == u64::MAX && result.is_none())
        || (current < u64::MAX && result.is_some() && result.unwrap() as int == current as int + 1)
}
pub open spec fn reservation_authority_rule(source: &str, fence: Option<u64>, legacy_operation: &str, result: (&str,u64)) -> bool {
    (fence.is_some() && result.0@ == source@ && result.1 == fence.unwrap())
        || (fence.is_none() && result.0@ == legacy_operation@ && result.1 == 1)
}
pub open spec fn default_retry_seconds(attempts: u32) -> int {
    if attempts == 1 { 2 } else if attempts == 2 { 4 } else if attempts == 3 { 8 }
    else if attempts == 4 { 16 } else if attempts == 5 { 32 } else { 60 }
}
pub open spec fn failure_retry_rule(conflict: bool, attempts: u32, rate_limit: Option<u64>, jitter_seed: u64, now: u64, result: Option<(u32,u64)>) -> bool {
    if conflict { result.is_none() } else {
        result.is_some() && {
            let (next, retry_at) = result.unwrap();
            let delay = if rate_limit.is_some() { rate_limit.unwrap() as int } else {
                default_retry_seconds(next) + jitter_seed as int % 3
            };
            (if attempts == u32::MAX { next == u32::MAX } else { next as int == attempts as int + 1 })
                && (if now as int + delay >= u64::MAX { retry_at == u64::MAX }
                    else { retry_at as int == now as int + delay })
        }
    }
}
pub open spec fn sweep_allocation_rule(generation: u64, funded: u64, status: SandboxStatus, stopped: bool, running: bool, cpu: u32, memory: u32, disk: u32, result: SweepAllocation) -> bool {
    let compute = running && !stopped;
    let same_generation = generation == funded && !(status is Reviving || status is Rotating);
    result.running == compute && result.disk_gib == disk
        && (if compute { result.cpu_millis == cpu && result.memory_mib == memory } else { result.cpu_millis == 0 && result.memory_mib == 0 })
        && result.replacement_pending == !same_generation
        && result.should_fund == (same_generation && (compute || disk > 0))
}
pub open spec fn sweep_deadline_rule(replacing: bool, bound: bool, stopped: bool, covered_until: u64, now: u64, result: bool) -> bool {
    result == (!replacing && bound && !stopped && covered_until > now)
}
pub open spec fn evidence_backlog_rule(windows: usize, result: bool) -> bool {
    result == (windows >= 32)
}
pub open spec fn requote_rule(quote: bool, current: bool, result: bool) -> bool {
    !result == (quote && current)
}
pub open spec fn unbilled_admission_rule(current: bool, pending: bool, windows: usize, result: bool) -> bool {
    result == (!current && !pending && windows == 0)
}
pub open spec fn evidence_header_rule(expected: Option<u64>, observed: u64, sandbox: &str, owner: &str, event_sandbox: &str, event_owner: &str, result: bool) -> bool {
    result == (expected == Some(observed) && sandbox@ == event_sandbox@ && owner@ == event_owner@)
}
pub open spec fn pre_enrollment_scan_rule(acknowledged: u64, ended_at: u64, covered_from: u64, result: bool) -> bool {
    result == (acknowledged == 0 && ended_at < covered_from)
}
pub open spec fn acknowledged_interval_rule(ended_at: u64, covered_until: u64, result: bool) -> bool {
    !result == (ended_at > covered_until)
}
pub open spec fn missing_retry_extension_rule(observed: u64, current: u64, due: u64, new_due: u64, result: Option<u64>) -> bool {
    if observed != current { result.is_none() } else {
        result.is_some() && result.unwrap() >= due && result.unwrap() >= new_due
            && (result.unwrap() == due || result.unwrap() == new_due)
    }
}
pub open spec fn missing_unresolved_rule(windows: usize, pending: bool, result: bool) -> bool {
    !result == (windows == 0 && !pending)
}
pub open spec fn elapsed_usage_rule(started_at: u64, ended_at: u64, result: Option<u64>) -> bool {
    if ended_at < started_at { result.is_none() } else { result.is_some() && result.unwrap() as int == ended_at as int - started_at as int }
}

pub open spec fn funding_generation_seed_rule(
    sandbox: &str, owner: &str, lease: Option<(&str, u64)>, generation: u64,
    result: FundingGenerationSeed<'_>,
) -> bool {
    result.sandbox@ == sandbox@ && result.owner@ == owner@
    && result.generation == generation && result.slot == 0
    && match lease {
        Some((operation, fence)) =>
            result.operation_prefix@ == operation@ && result.operation_suffix@ == ""@ && result.fence == fence,
        None =>
            result.operation_prefix@ == sandbox@ && result.operation_suffix@ == ":initial"@ && result.fence == 1,
    }
}

pub open spec fn maximum_funding_allocation_rule(
    cpu: u32, memory: u32, home: Option<u32>, result: (bool, u32, u32, u32),
) -> bool {
    result.0 && result.1 == cpu && result.2 == memory
    && match home { Some(size) => result.3 == size, None => result.3 == 0 }
}
}

verus! {
pub open spec fn funding_reset_rule(
    unbilled: Option<u64>, current: bool, pending: bool, windows: usize, result: Option<bool>,
) -> bool {
    (unbilled.is_none() && result.is_none())
        || (unbilled.is_some() && result == Some(!current && !pending && windows == 0))
}

pub open spec fn funding_observed_advance_rule(
    current: u64, target: u64, cutoff: Option<u64>, now: u64, windows: usize, result: GenerationAdvance,
) -> bool {
    let retained = windows > 0 || (cutoff.is_some() && cutoff.unwrap() > now);
    let next = target as int == current as int + 1;
    match result {
        GenerationAdvance::Current => current == target,
        GenerationAdvance::Overflow => current == u64::MAX && current != target,
        GenerationAdvance::NonConsecutive => current < u64::MAX && current != target && !next,
        GenerationAdvance::Retained => next && retained,
        GenerationAdvance::Advance => next && !retained,
    }
}

pub open spec fn funding_observed_current_rule(
    target: u64, request: (u32, u32, u32), observed: Option<CurrentFundingWindow>,
    now: u64, result: Option<CurrentCoverage>,
) -> bool {
    match result {
        None => observed.is_none() || observed.unwrap().generation != target,
        Some(coverage) => observed.is_some() && observed.unwrap().generation == target
            && funding_current_rule(
                request.0 <= observed.unwrap().capacity.0
                    && request.1 <= observed.unwrap().capacity.1
                    && request.2 <= observed.unwrap().capacity.2,
                observed.unwrap().until, now, coverage),
    }
}

pub open spec fn funding_observed_quote_rule(
    request: QuoteSubject, quoted: QuoteSubject, accept_before: u64, now: u64, result: bool,
) -> bool {
    result == (request.owner@ == quoted.owner@ && request.sandbox@ == quoted.sandbox@
        && request.allocation == quoted.allocation && now < accept_before)
}
}

verus! {
pub open spec fn funding_byte_sum(operation: Seq<u8>) -> int
    decreases operation.len(),
{
    if operation.len() == 0 { 0 }
    else { funding_byte_sum(operation.drop_last()) + operation.last() as int }
}

pub open spec fn funding_operation_seed_rule(operation: &[u8], seed: u64) -> bool {
    seed as int == funding_byte_sum(operation@) % 18446744073709551616int
}

pub open spec fn funding_provider_failure_retry_rule(
    cause: &FundingError, operation: &[u8], attempts: u32, now: u64, result: Option<(u32, u64)>,
) -> bool {
    if cause is Conflict { result.is_none() }
    else if let Some((next, retry_at)) = result {
        let retry_delay = match cause {
            FundingError::RateLimited(seconds) => *seconds as int,
            _ => default_retry_seconds(next) + (funding_byte_sum(operation@) % 18446744073709551616int) % 3,
        };
        (if attempts == u32::MAX { next == u32::MAX } else { next as int == attempts as int + 1 })
            && retry_at as int == if now as int + retry_delay > u64::MAX {
                u64::MAX as int
            } else {
                now as int + retry_delay
            }
    } else { false }
}

pub open spec fn funding_missing_sandbox_rule(now: u64, result: MissingSandboxReconciliation) -> bool {
    result.stopped && result.retained_disk_gib == 0
    && (if now as int + 60 < u64::MAX {
        result.retry_at as int == now as int + 60
    } else { result.retry_at == u64::MAX })
}

pub open spec fn funding_missing_lookup_rule(
    cause: &FundingError, attempts: u32, retry_at: u64, now: u64, result: (u32, u64),
) -> bool {
    (if attempts == u32::MAX { result.0 == u32::MAX } else { result.0 as int == attempts as int + 1 })
    && match cause {
        FundingError::RateLimited(delay) => missing_retry_rule(now, *delay, result.1),
        _ => result.1 == retry_at,
    }
}
}

verus! {
pub open spec fn funding_scan_cursor_rule(acknowledged: u64, scanned: u64, result: u64) -> bool {
    result >= acknowledged && result >= scanned && (result == acknowledged || result == scanned)
}

pub open spec fn funding_scan_row_rule(cursor: u64, revision: u64, result: bool) -> bool {
    !result <==> revision <= cursor
}

pub open spec fn funding_ack_cursor_rule(intervals: &[(u64, u64)], limit: u64, previous: u64, result: u64) -> bool {
    (result == previous && (forall|i: int| 0 <= i < intervals@.len() ==> (#[trigger] intervals@[i]).1 > limit))
    || (exists|position: int| 0 <= position < intervals@.len()
        && (#[trigger] intervals@[position]).1 <= limit && result == intervals@[position].0
        && (forall|later: int| position < later < intervals@.len() ==> (#[trigger] intervals@[later]).1 > limit))
}

pub open spec fn funding_history_row(
    row: FundingHistoryRow<'_>, covered_from: u64, sandbox: &str, owner: &str, revision: int,
) -> bool {
    row.ended_at < covered_from && row.revision as int == revision
        && row.sandbox@ == sandbox@ && row.owner@ == owner@
}

pub open spec fn funding_history_prefix_rule(
    acknowledged: u64, after: u64, covered_from: u64, sandbox: &str, owner: &str,
    rows: &[FundingHistoryRow<'_>], result: Option<u64>,
) -> bool {
    if acknowledged != 0 { result == Some(after) }
    else {
        match result {
            Some(cursor) => {
                let end = cursor as int - after as int;
                0 <= end <= rows@.len()
                    && (end == rows@.len() || rows@[end].ended_at >= covered_from)
                    && (forall|i: int| 0 <= i < end ==> funding_history_row(
                        #[trigger] rows@[i], covered_from, sandbox, owner, after as int + i + 1))
            },
            None => exists|bad: int| 0 <= bad < rows@.len()
                && (forall|i: int| 0 <= i <= bad ==> (#[trigger] rows@[i]).ended_at < covered_from)
                && !funding_history_row(rows@[bad], covered_from, sandbox, owner, after as int + bad + 1),
        }
    }
}

pub open spec fn funding_interval_suffix(
    rows: Seq<FundingIntervalRow<'_>>, bounds: FundingIntervalBounds<'_>, cursor: u64,
    index: int, observed_until: u64, previous_end: Option<u64>, selected: Seq<usize>,
) -> Result<Option<Seq<usize>>, FundingIntervalRefusal>
    decreases rows.len() - index,
{
    use FundingIntervalRefusal::*;
    if cursor == u64::MAX { Err(RevisionOverflow) }
    else if index < 0 || index >= rows.len() { Ok(None) }
    else {
        let row = rows[index];
        let start = row.started_at;
        let end = row.identity.ended_at;
        let next = row.identity.revision;
        let clipped = if end < bounds.until { end } else { bounds.until };
        if next as int != cursor as int + 1
            || row.identity.sandbox@ != bounds.sandbox@
            || row.identity.owner@ != bounds.owner@ { Err(ForeignOrGap) }
        else if next == u64::MAX { Err(RevisionOverflow) }
        else if end < start { Err(Negative) }
        else if row.calculated_quantity != Some(row.measured_quantity) { Err(Quantity) }
        else if end < bounds.from {
            funding_interval_suffix(rows, bounds, next, index + 1, observed_until, previous_end, selected)
        }
        else if start >= bounds.until { Ok(None) }
        else if end > bounds.now { Err(Future) }
        else if !(previous_end.is_none() || previous_end == Some(start))
            || observed_until < start || observed_until < bounds.from
            || (observed_until != start && observed_until != bounds.from) { Err(GapOrOverlap) }
        else if clipped > observed_until
            && (row.capacity.0 > bounds.capacity.0
                || row.capacity.1 > bounds.capacity.1
                || row.capacity.2 > bounds.capacity.2) { Err(OverAllocation) }
        else if selected.len() >= 1024 { Err(TooMany) }
        else if clipped == bounds.until { Ok(Some(selected.push(index as usize))) }
        else {
            funding_interval_suffix(rows, bounds, next, index + 1, clipped, Some(end), selected.push(index as usize))
        }
    }
}

pub open spec fn funding_interval_prefix_rule(
    rows: &[FundingIntervalRow<'_>], after: u64, bounds: FundingIntervalBounds<'_>,
    result: Result<Option<Vec<usize>>, FundingIntervalRefusal>,
) -> bool {
    let actual = match result {
        Ok(Some(indices)) => Ok(Some(indices@)),
        Ok(None) => Ok(None),
        Err(refusal) => Err(refusal),
    };
    actual == funding_interval_suffix(rows@, bounds, after, 0, bounds.from, None, Seq::empty())
}

pub open spec fn funding_evidence_action_rule(
    until: u64, now: u64, frozen: bool, result: FundingEvidenceAction,
) -> bool {
    match result {
        FundingEvidenceAction::Wait => now < until,
        FundingEvidenceAction::Freeze => now >= until && !frozen,
        FundingEvidenceAction::AlreadyFrozen => now >= until && frozen,
    }
}
}

verus! {
pub open spec fn funding_sweep_due_rule(unbilled_generation: Option<u64>, result: bool) -> bool {
    !result <==> unbilled_generation.is_some()
}

pub open spec fn funding_continue_evidence_rule(failure: &FundingError, result: bool) -> bool {
    !result <==> failure is Conflict
}

pub open spec fn funding_sweep_retry_rule(now: u64, result: u64) -> bool {
    result as int <= now as int + 5
    && (result == u64::MAX || result as int == now as int + 5)
}

pub open spec fn confirmed_funding_rule(
    generation: u64, unbilled: Option<u64>, receipt: Option<u64>, result: ConfirmedFunding,
) -> bool {
    match result {
        ConfirmedFunding::Unbilled => unbilled == Some(generation),
        ConfirmedFunding::Missing => unbilled != Some(generation) && receipt.is_none(),
        ConfirmedFunding::Inspect { until } => unbilled != Some(generation) && receipt == Some(until),
    }
}

pub open spec fn funding_coverage_effect_rule(
    from: u64, until: u64, started: u64, elapsed: u64, attached: bool, result: FundingCoverageEffect,
) -> bool {
    let sum = started as int + elapsed as int;
    let now = if sum >= u64::MAX { u64::MAX as int } else { sum };
    let live = from as int <= now && until as int - now > 2;
    match result {
        FundingCoverageEffect::Expired => !live,
        FundingCoverageEffect::Current => live && !attached,
        FundingCoverageEffect::PublishDeadline => live && attached,
    }
}

pub open spec fn funding_settle_rule(completion: Completion, unbilled: Option<u64>, result: bool) -> bool {
    !result <==> !(completion is Current) || unbilled.is_some()
}

pub open spec fn funding_count_completed_rule(completed: usize, succeeded: bool, result: usize) -> bool {
    result as int == if succeeded && completed < usize::MAX { completed as int + 1 } else { completed as int }
}

pub open spec fn funding_checkpoint_rule(retained: usize, result: bool) -> bool {
    result <==> 0 < retained
}
}
