use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
    provision_missing_funding, provision_missing_funding_pending,
    MissingFundingAction as Action, MissingFundingObservation as Observation,
    MissingFundingAuthority, MissingFundingIdentity, MissingFundingPending,
    MissingFundingPredecessor, MissingFundingQuote, MissingFundingRetry,
    MissingFundingRetryAction, provision_missing_funding_retry,
    missing_funding_pending_valid, provision_missing_funding_pending_result,
    provision_missing_funding_unresolved, provision_missing_funding_unresolved_result,
};
use vstd::prelude::*;

verus! {

proof fn pending_refusal<Request>(
    authority: MissingFundingAuthority<'_>,
    pending: MissingFundingPending<'_, Request>,
    result: Result<Option<Request>, ()>,
)
    requires
        provision_missing_funding_pending_result(authority, Some(pending), result),
        !missing_funding_pending_valid(authority, pending),
    ensures
        result == Err(()),
{
    reveal_with_fuel(missing_funding_pending_valid, 0);
    reveal(provision_missing_funding_pending_result);
    assert(!(result matches Ok(None)));
    if let Ok(Some(got)) = result {
        assert(got == pending.payload);
        assert(missing_funding_pending_valid(authority, pending));
        assert(false);
    }
    assert(!(result is Ok));
    assert(result is Err);
    assert(result->Err_0 == ());
    assert(result =~= Err(()));
    assert(result == Err(()));
}

pub fn check_provision_missing_funding(request: u32, receipt: u64, original: u8, not_found: u8) {
    let evidence = provision_missing_funding::<u32, u64, u8>(Observation::Evidence(Ok(())));
    let evidence_error = provision_missing_funding::<u32, u64, u8>(Observation::Evidence(Err((original, None))));
    let rate_limit = provision_missing_funding::<u32, u64, u8>(Observation::Evidence(Err((original, Some(120)))));
    let pending = provision_missing_funding::<u32, u64, u8>(Observation::CheckedPending(Ok(Some(request))));
    let no_pending = provision_missing_funding::<u32, u64, u8>(Observation::CheckedPending(Ok(None)));
    let bad_pending = provision_missing_funding::<u32, u64, u8>(Observation::CheckedPending(Err(original)));
    let found = provision_missing_funding(Observation::Lookup { request, reply: Ok(Some(receipt)), not_found });
    let missing = provision_missing_funding::<u32, u64, u8>(Observation::Lookup { request, reply: Ok(None), not_found });
    let error = provision_missing_funding::<u32, u64, u8>(Observation::Lookup { request, reply: Err(original), not_found });
    assert(evidence is CheckPending && evidence_error == Action::Refuse(original) && rate_limit == Action::ExtendEvidenceRetry(original, 120) && pending == Action::LookUp(request) && no_pending is SaveRemaining && bad_pending == Action::Refuse(original) && found == Action::Adopt(request, receipt) && missing == Action::RecordFailure(not_found) && error == Action::RecordFailure(original)); // checks provision_missing_funding_result with provision_missing_funding_client::check_provision_missing_funding in fenced_timeout::provision_missing_funding::missing_parent_adopts_the_exact_window_or_records_without_reserve
}

pub fn check_provision_missing_funding_pending(request: &str, operation: &str, quote: &str, window: &str, owner: &str, sandbox: &str, payload: u64) {
    proof! {
        reveal(provision_missing_funding_pending_result);
    }
    let identity = MissingFundingIdentity { owner, sandbox };
    let retained_quote = MissingFundingQuote { quote, identity };
    let current = MissingFundingPredecessor { window, request, identity, generation: 7 };
    assert(identity.owner@ == owner@ && identity.sandbox@ == sandbox@);
    assert(retained_quote.quote@ == quote@ && retained_quote.identity.owner@ == owner@ && retained_quote.identity.sandbox@ == sandbox@);
    assert(current.generation == 7 && current.window@ == window@ && current.request@ == request@);
    let accepted_authority = MissingFundingAuthority { identity, generation: 6, operation, current: None, quote: Some(retained_quote) };
    let accepted_pending = MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: None, payload };
    assert(accepted_authority.current is None && accepted_authority.generation == 6 && accepted_authority.operation@ == operation@);
    assert(accepted_pending.previous is None && accepted_pending.generation == 6 && accepted_pending.payload == payload);
    assert(accepted_pending.request@ == request@ && accepted_pending.operation@ == operation@ && accepted_pending.quote.quote@ == quote@);
    assert(accepted_pending.operation@ == accepted_authority.operation@);
    assert(accepted_pending.quote.identity.owner@ == accepted_authority.identity.owner@ && accepted_pending.quote.identity.sandbox@ == accepted_authority.identity.sandbox@);
    assert(accepted_authority.quote matches Some(seen) && seen.quote@ == quote@ && seen.identity.owner@ == owner@ && seen.identity.sandbox@ == sandbox@);
    assert(request@.len() > 0 && operation@.len() > 0 && quote@.len() > 0 ==> missing_funding_pending_valid(accepted_authority, accepted_pending)) by {
        reveal(missing_funding_pending_valid);
    }
    let accepted = provision_missing_funding_pending(accepted_authority, Some(accepted_pending));
    let changed_authority = MissingFundingAuthority { identity, generation: 6, operation, current: Some(current), quote: Some(retained_quote) };
    let changed_pending = MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: Some(window), payload };
    let ghost changed_authority_g = changed_authority;
    let ghost changed_pending_g = changed_pending;
    assert(!missing_funding_pending_valid(changed_authority_g, changed_pending_g)) by {
        reveal(missing_funding_pending_valid);
    }
    assert(changed_authority_g == changed_authority && changed_pending_g == changed_pending);
    let changed = provision_missing_funding_pending(changed_authority, Some(changed_pending));
    proof! {
        pending_refusal(changed_authority_g, changed_pending_g, changed);
    }
    assert(changed == Err(()));
    let bare_authority = MissingFundingAuthority { identity, generation: 6, operation, current: None, quote: None };
    let bare_pending = MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: None, payload };
    let ghost bare_authority_g = bare_authority;
    let ghost bare_pending_g = bare_pending;
    assert(bare_authority_g.quote is None);
    assert(!missing_funding_pending_valid(bare_authority_g, bare_pending_g)) by {
        reveal(missing_funding_pending_valid);
    }
    assert(bare_authority_g == bare_authority && bare_pending_g == bare_pending);
    let no_quote = provision_missing_funding_pending(bare_authority, Some(bare_pending));
    proof! {
        pending_refusal(bare_authority_g, bare_pending_g, no_quote);
    }
    assert(no_quote == Err(()));
    assert((request@.len() > 0 && operation@.len() > 0 && quote@.len() > 0 ==> accepted == Ok(Some(payload))) && changed == Err(()) && no_quote == Err(())); // checks provision_missing_funding_pending_result with provision_missing_funding_client::check_provision_missing_funding_pending in fenced_timeout::provision_missing_funding::missing_parent_checks_exact_pending_before_ledger_lookup
}

pub fn check_provision_missing_funding_retry(parent: u32, error: u8) {
    use MissingFundingRetry as Observation;
    use MissingFundingRetryAction as Action;
    let initial = provision_missing_funding_retry::<u32, u8>(Observation::Start(500));
    let absent = provision_missing_funding_retry::<u32, u8>(Observation::Lookup { now: 500, retry_after: None, attempts: 4 });
    let limited = provision_missing_funding_retry::<u32, u8>(Observation::Lookup { now: 500, retry_after: Some(120), attempts: u32::MAX });
    let short = provision_missing_funding_retry::<u32, u8>(Observation::Lookup { now: 500, retry_after: Some(1), attempts: 2 });
    let extend = provision_missing_funding_retry::<u32, u8>(Observation::Evidence { now: 500, retry_after: 120, observed_revision: 9, durable: Ok(Some((parent, 9, 800))) });
    let replaced = provision_missing_funding_retry::<u32, u8>(Observation::Evidence { now: 500, retry_after: 120, observed_revision: 9, durable: Ok(Some((parent, 10, 800))) });
    let failed = provision_missing_funding_retry::<u32, u8>(Observation::Evidence { now: 500, retry_after: 120, observed_revision: 9, durable: Err(error) });
    assert(initial == Action::MarkStopped(560) && absent == Action::RecordLookup(None, 5) && limited == Action::RecordLookup(Some(620), u32::MAX) && short == Action::RecordLookup(Some(560), 3) && extend == Action::ExtendEvidence(parent, 800) && replaced is Conflict && failed == Action::Refuse(error)); // checks provision_missing_funding_retry_result with provision_missing_funding_client::check_provision_missing_funding_retry in fenced_timeout::provision_missing_funding::missing_parent_lookup_attempt_and_evidence_cas_have_distinct_retry_updates
}

pub fn check_provision_missing_funding_unresolved() {
    let kept = provision_missing_funding_unresolved(2, false, 7u8);
    let pending = provision_missing_funding_unresolved(0, true, 7u8);
    let clear = provision_missing_funding_unresolved::<u8>(0, false, 7);
    proof! {
        reveal(provision_missing_funding_unresolved_result);
    }
    assert(clear is None);
    assert(kept == Some(7) && kept != Some(4) && pending == Some(7)); // checks provision_missing_funding_unresolved_result with provision_missing_funding_client::check_provision_missing_funding_unresolved in fenced_timeout::provision_missing_funding::unresolved_marker_stays_while_windows_or_pending_remain
}

}
