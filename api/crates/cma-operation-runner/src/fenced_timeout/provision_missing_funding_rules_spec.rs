verus! {

pub open spec fn provision_missing_funding_result<Request, Receipt, Error>(
    observed: MissingFundingObservation<Request, Receipt, Error>,
    action: MissingFundingAction<Request, Receipt, Error>,
) -> bool {
    use MissingFundingAction as Action;
    use MissingFundingObservation as Observation;
    match action {
        Action::CheckPending => observed == Observation::Evidence(Ok(())),
        Action::LookUp(request) => observed == Observation::CheckedPending(Ok(Some(request))),
        Action::SaveRemaining => observed == Observation::CheckedPending(Ok(None)),
        Action::Adopt(request, receipt) =>
            observed matches Observation::Lookup { request: saved, reply: Ok(Some(original)), .. }
                && saved == request && original == receipt,
        Action::Refuse(error) => observed == Observation::Evidence(Err((error, None)))
            || observed == Observation::CheckedPending(Err(error)),
        Action::ExtendEvidenceRetry(error, delay) => observed == Observation::Evidence(Err((error, Some(delay)))),
        Action::RecordFailure(error) =>
            (observed matches Observation::Lookup { reply: Err(original), .. } && original == error)
            || (observed matches Observation::Lookup { reply: Ok(None), not_found, .. } && not_found == error),
    }
}

pub open spec fn missing_funding_pending_valid<Request>(
    authority: MissingFundingAuthority<'_>,
    pending: MissingFundingPending<'_, Request>,
) -> bool {
    let prior = (pending.previous is None && authority.current is None)
        || (pending.previous matches Some(previous)
            && (authority.current matches Some(current)
                && previous@ == current.window@
                && current.identity.owner@ == authority.identity.owner@
                && current.identity.sandbox@ == authority.identity.sandbox@
                && current.generation <= authority.generation
                && current.request@ != pending.request@));
    &&& pending.quote.identity.owner@ == authority.identity.owner@
    &&& pending.quote.identity.sandbox@ == authority.identity.sandbox@
    &&& pending.generation == authority.generation
    &&& pending.operation@ == authority.operation@
    &&& pending.request@.len() > 0
    &&& pending.operation@.len() > 0
    &&& pending.quote.quote@.len() > 0
    &&& prior
    &&& (authority.quote matches Some(quote)
        && quote.quote@ == pending.quote.quote@
        && quote.identity.owner@ == authority.identity.owner@
        && quote.identity.sandbox@ == authority.identity.sandbox@)
}

pub open spec fn provision_missing_funding_pending_result<Request>(
    authority: MissingFundingAuthority<'_>,
    pending: Option<MissingFundingPending<'_, Request>>,
    result: Result<Option<Request>, ()>,
) -> bool {
    match result {
        Ok(None) => pending is None,
        Ok(Some(request)) => pending matches Some(original)
            && request == original.payload && missing_funding_pending_valid(authority, original),
        Err(()) => pending matches Some(original) && !missing_funding_pending_valid(authority, original),
    }
}

pub open spec fn missing_funding_due(now: u64, retry_after: u64) -> int {
    let delay = if retry_after > 60 { retry_after as int } else { 60 };
    let due = now as int + delay;
    if due < i64::MAX as int { due } else { i64::MAX as int }
}

pub open spec fn provision_missing_funding_retry_result<Parent, Error>(
    observed: MissingFundingRetry<Parent, Error>,
    action: MissingFundingRetryAction<Parent, Error>,
) -> bool {
    use MissingFundingRetry as Observation;
    use MissingFundingRetryAction as Action;
    match action {
        Action::MarkStopped(retry_at) => observed matches Observation::Start(now)
            && retry_at as int == if now as int + 60 < u64::MAX as int { now as int + 60 } else { u64::MAX as int },
        Action::RecordLookup(when, updated_attempts) =>
            observed matches Observation::Lookup { now, retry_after, attempts }
                && (updated_attempts as int == if attempts < u32::MAX { attempts as int + 1 } else { u32::MAX as int })
                && match when {
                    None => retry_after is None,
                    Some(due) => retry_after matches Some(delay) && due as int == missing_funding_due(now, delay),
                },
        Action::ExtendEvidence(parent, retry_at) =>
            observed matches Observation::Evidence {
                now, retry_after, observed_revision, durable: Ok(Some((saved, revision, previous))),
            } && saved == parent && observed_revision == revision
                && ({
                    let due = missing_funding_due(now, retry_after);
                    retry_at as int == if previous as int > due { previous as int } else { due }
                }),
        Action::Refuse(error) => observed matches Observation::Evidence { durable: Err(original), .. }
            && original == error,
        Action::Conflict => (observed matches Observation::Evidence { durable: Ok(None), .. })
            || (observed matches Observation::Evidence { observed_revision, durable: Ok(Some((_, revision, _))), .. }
                && observed_revision != revision),
    }
}

pub open spec fn provision_missing_funding_unresolved_result<Marker>(
    retained: usize, pending: bool, marker: Marker, result: Option<Marker>,
) -> bool {
    (retained != 0 || pending) && result == Some(marker)
        || (retained == 0 && !pending && result is None)
}

}
