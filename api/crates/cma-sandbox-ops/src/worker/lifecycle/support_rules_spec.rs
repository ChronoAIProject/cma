verus! {
pub open spec fn roster_entry_matches(entry: RosterEntry<'_>, sandbox: &str, owner: &str) -> bool {
    entry.sandbox@ == sandbox@ && entry.owner@ == owner@
}

pub open spec fn lifecycle_roster_lineage_rule(
    roster: &[RosterEntry<'_>], sandbox: &str, owner: &str, valid: bool,
) -> bool {
    valid <==> forall|i: int| 0 <= i < roster@.len()
        ==> #[trigger] roster_entry_matches(roster@[i], sandbox, owner)
}

pub open spec fn retained_store_failure_rule<Text>(
    observed: RetainedStoreFailure<Text>, result: RetainedFailure<Text>,
) -> bool {
    match result {
        RetainedFailure::CustodyLost => observed is Conflict || observed is Missing,
        RetainedFailure::Unavailable(message) => observed == RetainedStoreFailure::Unavailable(message),
        RetainedFailure::Refused(message) => observed == RetainedStoreFailure::Other(message),
        RetainedFailure::RetainedRuntimeUnverified => false,
    }
}

pub open spec fn retained_scope_failure_rule<Delay, Wake>(
    observed: PhaseBError<Delay, Wake>, result: RetainedFailure<&'static str>,
) -> bool {
    match result {
        RetainedFailure::CustodyLost => observed is CustodyLost,
        RetainedFailure::Unavailable(text) => (observed is RetryAfter || observed is RetryNativeHomeAt)
            && text@ == "provider scope temporarily unavailable"@,
        RetainedFailure::Refused(text) => (observed is Fatal || observed is CreateCredentialExpiry)
            && text@ == "provider scope refused"@,
        RetainedFailure::RetainedRuntimeUnverified => observed is RetainedRuntimeUnverified,
    }
}

pub open spec fn retained_provider_failure_rule(
    observed: RetainedProviderFailure, result: PhaseBError<u64, ()>,
) -> bool {
    &&& (result is CustodyLost) <==> observed is StaleFence
    &&& (result is Fatal) <==> observed is Other
    &&& (result == PhaseBError::RetryAfter(1)) <==>
        !(observed is StaleFence || observed is Other)
}
}
