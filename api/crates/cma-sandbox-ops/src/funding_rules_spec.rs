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

pub open spec fn funding_receipt_rule(request: FundingTerms, seconds: u64, receipt: ReceiptTerms, allocation_matches: bool, predecessor: Option<(u64,u64)>, result: bool) -> bool {
    let exact = request.request@ == receipt.identity.request@ && request.quote@ == receipt.identity.quote@
        && request.owner@ == receipt.identity.owner@ && request.sandbox@ == receipt.identity.sandbox@
        && request.generation == receipt.identity.generation && allocation_matches && receipt.window@.len() > 0;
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
pub open spec fn new_receipt_rule(pending_matches: bool, current_duplicate: bool, retained_duplicate: bool, result: bool) -> bool {
    result == (pending_matches && !current_duplicate && !retained_duplicate)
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
}
