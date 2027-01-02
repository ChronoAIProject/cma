use cma_operation_runner::fenced_timeout::provision_missing_funding_rules::{
    provision_missing_funding, provision_missing_funding_pending,
    MissingFundingAction as Action, MissingFundingObservation as Observation,
    MissingFundingAuthority, MissingFundingIdentity, MissingFundingPending,
    MissingFundingPredecessor, MissingFundingQuote, MissingFundingRetry,
    MissingFundingRetryAction, provision_missing_funding_retry,
};
use vstd::prelude::*;

verus! {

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
    let identity = MissingFundingIdentity { owner, sandbox };
    let retained_quote = MissingFundingQuote { quote, identity };
    let current = MissingFundingPredecessor { window, request, identity, generation: 7 };
    let accepted = provision_missing_funding_pending(
        MissingFundingAuthority { identity, generation: 6, operation, current: None, quote: Some(retained_quote) },
        Some(MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: None, payload }),
    );
    let changed = provision_missing_funding_pending(
        MissingFundingAuthority { identity, generation: 6, operation, current: Some(current), quote: Some(retained_quote) },
        Some(MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: Some(window), payload }),
    );
    let no_quote = provision_missing_funding_pending(
        MissingFundingAuthority { identity, generation: 6, operation, current: None, quote: None },
        Some(MissingFundingPending { request, operation, generation: 6, quote: retained_quote, previous: None, payload }),
    );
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

}
