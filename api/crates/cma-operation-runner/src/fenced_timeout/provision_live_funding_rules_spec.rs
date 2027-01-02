verus! {

pub open spec fn live_funding_entry_matches(entry: LiveFundingEntry<'_>) -> bool {
    entry.owner.0@ == entry.owner.1@ && entry.sandbox.0@ == entry.sandbox.1@
}

pub open spec fn live_funding_same_generation(entry: LiveFundingEntry<'_>) -> bool {
    entry.unbilled_generation == Some(entry.generation)
}

pub open spec fn live_funding_stops(entry: LiveFundingEntry<'_>) -> bool {
    entry.stopped && entry.current_generation == entry.generation
}

pub open spec fn live_funding_retry_scheduled(entry: LiveFundingEntry<'_>) -> bool {
    entry.has_last_error && entry.retry_at > entry.now
}

pub open spec fn live_generation_replaced(selection: LiveFundingSelection) -> bool {
    selection.generation as int == selection.current_generation as int + 1
}

pub open spec fn live_funding_prior_blocks(selection: LiveFundingSelection) -> bool {
    selection.retained_count != 0
        || (selection.current matches Some(window) && window.covered_until > selection.now)
}

pub open spec fn live_funding_allocation_fits(
    required: LiveFundingAllocation, funded: LiveFundingAllocation,
) -> bool {
    required.cpu_millis <= funded.cpu_millis
        && required.memory_mib <= funded.memory_mib
        && required.disk_gib <= funded.disk_gib
}

pub open spec fn live_funding_past_margin(until: u64, now: u64) -> bool {
    until as int > now as int + 30
}

pub open spec fn live_funding_ready_to_reserve(selection: LiveFundingSelection) -> bool {
    selection.unbilled_generation is None
        && selection.generation == selection.current_generation
        && (selection.current is None
            || (selection.current matches Some(window)
                && (window.generation != selection.generation
                    || (live_funding_allocation_fits(selection.required, window.allocation)
                        && window.covered_until > selection.now
                        && !live_funding_past_margin(window.covered_until, selection.now)))))
}

pub open spec fn live_funding_selection_result<State, Quote, Error>(
    selection: LiveFundingSelection,
    action: LiveFundingAction<State, Quote, Error>,
) -> bool {
    use LiveFundingAction as Action;
    match action {
        Action::StartUnbilledGeneration(generation) =>
            selection.unbilled_generation is Some && generation == selection.generation,
        Action::StartReplacementGeneration(generation) =>
            selection.unbilled_generation is None && live_generation_replaced(selection)
                && !live_funding_prior_blocks(selection) && generation == selection.generation,
        Action::GenerationOverflow =>
            selection.unbilled_generation is None && selection.generation != selection.current_generation
                && selection.current_generation == u64::MAX,
        Action::WrongGeneration =>
            selection.unbilled_generation is None && selection.generation != selection.current_generation
                && selection.current_generation < u64::MAX && !live_generation_replaced(selection),
        Action::PriorCoverage =>
            selection.unbilled_generation is None && live_generation_replaced(selection)
                && live_funding_prior_blocks(selection),
        Action::InsufficientAllocation =>
            selection.unbilled_generation is None && selection.generation == selection.current_generation
                && (selection.current matches Some(window) && window.generation == selection.generation
                    && !live_funding_allocation_fits(selection.required, window.allocation)),
        Action::ExpiredCoverage =>
            selection.unbilled_generation is None && selection.generation == selection.current_generation
                && (selection.current matches Some(window) && window.generation == selection.generation
                    && live_funding_allocation_fits(selection.required, window.allocation)
                    && window.covered_until <= selection.now),
        Action::Funded =>
            selection.unbilled_generation is None && selection.generation == selection.current_generation
                && (selection.current matches Some(window) && window.generation == selection.generation
                    && live_funding_allocation_fits(selection.required, window.allocation)
                    && live_funding_past_margin(window.covered_until, selection.now)),
        Action::EvidenceBacklog => live_funding_ready_to_reserve(selection) && selection.retained_count >= 32,
        Action::GetQuote => live_funding_ready_to_reserve(selection) && selection.retained_count < 32
            && (!selection.has_quote || selection.current is None),
        Action::CommitPending => live_funding_ready_to_reserve(selection) && selection.retained_count < 32
            && selection.has_quote && selection.current is Some,
        _ => !(action is CreateState || action is UseState || action is Fund || action is ReturnUnbilled
            || action is RefuseIdentity || action is RefuseStopped || action is RetryScheduled
            || action is RecoverPending || action is ReadGeneration || action is CheckQuote
            || action is SaveExclusion || action is Refuse),
    }
}

pub open spec fn provision_live_funding_result<State, Quote, Error>(
    observed: LiveFundingObservation<'_, State, Quote, Error>,
    action: LiveFundingAction<State, Quote, Error>,
) -> bool {
    use LiveFundingObservation as Observation;
    use LiveFundingAction as Action;
    match observed {
        Observation::Load(Ok(None)) => action is CreateState,
        Observation::Load(Ok(Some(state))) => action == Action::UseState(state),
        Observation::Load(Err(error)) => action == Action::Refuse(error),
        Observation::Pending(present) => (action is RecoverPending && present) || (action is ReadGeneration && !present),
        Observation::Select(selection) => live_funding_selection_result(selection, action),
        Observation::Quote { reply: LiveFundingQuoteAnswer::Offered(quote), .. } => action == Action::CheckQuote(quote),
        Observation::Quote { reply: LiveFundingQuoteAnswer::Refused { error, not_enrolled }, current, pending, retained } => {
            let excluded = not_enrolled && !current && !pending && retained == 0;
            (excluded && action is SaveExclusion) || (!excluded && action == Action::Refuse(error))
        },
        Observation::Entry(entry) => {
            let matches = live_funding_entry_matches(entry);
            let unbilled = live_funding_same_generation(entry);
            let stopped = live_funding_stops(entry);
            let retry = live_funding_retry_scheduled(entry);
            (action is RefuseIdentity && !matches)
                || (action is ReturnUnbilled && matches && unbilled)
                || (action is RefuseStopped && matches && !unbilled && stopped)
                || (action is RetryScheduled && matches && !unbilled && !stopped && retry)
                || (action is Fund && matches && !unbilled && !stopped && !retry)
        },
    }
}

pub open spec fn provision_live_coverage_result<Window, Runtime, Error>(
    observed: LiveCoverageObservation<Window, Runtime, Error>,
    action: LiveCoverageAction<Window, Runtime, Error>,
) -> bool {
    use LiveCoverageAction as Action;
    use LiveCoverageObservation as Observation;
    match action {
        Action::RecordFailure(error) => observed == Observation::Funded(Err(error)),
        Action::ReadWindow => observed == Observation::Funded(Ok(())),
        Action::ReturnUnbilled =>
            observed matches Observation::AfterFund { unbilled_generation, requested_generation, .. }
                && unbilled_generation == Some(requested_generation),
        Action::MissingWindow =>
            observed matches Observation::AfterFund { unbilled_generation, requested_generation, current }
                && unbilled_generation != Some(requested_generation) && current is None,
        Action::SampleClock(window) =>
            observed matches Observation::AfterFund { unbilled_generation, requested_generation, current: Some(original) }
                && unbilled_generation != Some(requested_generation) && original == window,
        Action::QualifyRuntime(until, window) =>
            observed matches Observation::Live { until: original, bound, window: receipt }
                && bound && until == original && window == receipt,
        Action::SetDeadline(until, runtime) => observed == Observation::Runtime(until, Ok(Some(runtime))),
        Action::Conflict => observed matches Observation::Runtime(_, Ok(None)),
        Action::Refuse(error) =>
            (observed matches Observation::Runtime(_, Err(original)) && error == original)
            || (observed matches Observation::Deadline(_, Err(original)) && error == original),
        Action::ReturnCutoff(until) =>
            (observed matches Observation::Live { until: original, bound, .. } && !bound && until == original)
            || observed == Observation::Deadline(until, Ok(())),
    }
}

pub open spec fn live_funding_backoff(attempts: u32) -> int {
    if attempts == 0 { 1 }
    else if attempts == 1 { 2 }
    else if attempts == 2 { 4 }
    else if attempts == 3 { 8 }
    else if attempts == 4 { 16 }
    else if attempts == 5 { 32 }
    else { 60 }
}

pub open spec fn live_funding_saturated(value: int) -> int {
    if value < u64::MAX as int { value } else { u64::MAX as int }
}

pub open spec fn provision_live_funding_failure_result<Error>(
    failure: LiveFundingFailure<'_, Error>,
    previous: u32,
    jitter: u64,
    now: u64,
    action: LiveFundingFailureAction<'_, Error>,
) -> bool {
    match action {
        LiveFundingFailureAction::Skip => failure is Conflict,
        LiveFundingFailureAction::Save { error, attempts, retry_at } =>
            (attempts as int == if previous < u32::MAX { previous as int + 1 } else { u32::MAX as int })
            && ((failure matches LiveFundingFailure::RateLimited(original, delay)
                && error == original && retry_at as int == live_funding_saturated(now as int + delay as int))
            || (failure matches LiveFundingFailure::Other(original)
                && error == original && retry_at as int == live_funding_saturated(
                    now as int + live_funding_saturated(live_funding_backoff(attempts) + jitter as int)))),
    }
}

pub open spec fn funding_jitter_prefix(bytes: Seq<u8>, length: int) -> int
    decreases length
{
    if length <= 0 {
        0
    } else {
        (funding_jitter_prefix(bytes, length - 1) + bytes[length - 1] as int) % 3
    }
}

pub open spec fn provision_funding_jitter_result(operation: &[u8], result: u64) -> bool {
    result < 3 && result as int == funding_jitter_prefix(operation@, operation@.len() as int)
}

}
