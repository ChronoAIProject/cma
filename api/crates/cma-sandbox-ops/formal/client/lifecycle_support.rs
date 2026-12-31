use cma_operation_runner::fenced_timeout::PhaseBError;
use cma_sandbox_ops::worker::lifecycle::support_rules::*;

verus! {
pub fn check_lifecycle_roster_lineage_rule(roster: &[RosterEntry<'_>], sandbox: &str, owner: &str) {
    let result = lifecycle_roster_lineage(roster, sandbox, owner);
    let same = [RosterEntry { sandbox: "sbx", owner: "owner" }];
    let mixed = [
        RosterEntry { sandbox: "sbx", owner: "owner" },
        RosterEntry { sandbox: "sbx", owner: "foreign" },
    ];
    proof {
        reveal_strlit("owner");
        reveal_strlit("foreign");
        assert("owner"@ != "foreign"@);
        assert(same@.len() == 1);
        assert(mixed@.len() == 2);
        assert forall|index: int| 0 <= index < same@.len()
            implies #[trigger] roster_entry_matches(same@[index], "sbx", "owner") by {
            assert(index == 0);
        };
        assert(!roster_entry_matches(mixed@[1], "sbx", "owner"));
        assert(exists|index: int| 0 <= index < mixed@.len()
            && !#[trigger] roster_entry_matches(mixed@[index], "sbx", "owner"));

    }
    let accepted = lifecycle_roster_lineage(&same, "sbx", "owner");
    let refused = lifecycle_roster_lineage(&mixed, "sbx", "owner");
    let ghost exact = forall|i: int| 0 <= i < roster@.len() ==>
        #[trigger] roster_entry_matches(roster@[i], sandbox, owner);
    let ghost independent = forall|i: int| 0 <= i < roster@.len() ==>
        (#[trigger] roster@[i]).sandbox@ == sandbox@ && roster@[i].owner@ == owner@;
    proof {
        if exact {
            assert forall|i: int| 0 <= i < roster@.len() implies
                (#[trigger] roster@[i]).sandbox@ == sandbox@ && roster@[i].owner@ == owner@ by {
                assert(roster_entry_matches(roster@[i], sandbox, owner));
            };
        }
        if independent {
            assert forall|i: int| 0 <= i < roster@.len() implies
                #[trigger] roster_entry_matches(roster@[i], sandbox, owner) by {};
        }
    }
    assert(result == independent && accepted && !refused); // checks lifecycle_roster_lineage_rule with lifecycle_support::check_lifecycle_roster_lineage_rule in lifecycle_support::lifecycle_roster_lineage_rule
}

pub fn check_retained_store_failure_rule(value: RetainedStoreFailure<u64>) {
    let ghost before = value;
    let result = retained_store_failure(value);
    let unavailable = retained_store_failure(RetainedStoreFailure::Unavailable(17u64));
    let missing = retained_store_failure::<u64>(RetainedStoreFailure::Missing);
    let other = retained_store_failure(RetainedStoreFailure::Other(29u64));
    let ghost expected = match before {
        RetainedStoreFailure::Conflict | RetainedStoreFailure::Missing => RetainedFailure::CustodyLost,
        RetainedStoreFailure::Unavailable(message) => RetainedFailure::Unavailable(message),
        RetainedStoreFailure::Other(message) => RetainedFailure::Refused(message),
    };
    assert(result == expected && unavailable == RetainedFailure::Unavailable(17u64) && missing is CustodyLost && other == RetainedFailure::Refused(29u64)); // checks retained_store_failure_rule with lifecycle_support::check_retained_store_failure_rule in lifecycle_support::retained_store_failure_rule
}

pub fn check_retained_scope_failure_rule(value: PhaseBError<u64, u64>) {
    let ghost before = value;
    let result = retained_scope_failure(value);
    let delay = retained_scope_failure::<u64, ()>(PhaseBError::RetryAfter(7));
    let fatal = retained_scope_failure::<u64, ()>(PhaseBError::Fatal);
    let unverified = retained_scope_failure::<u64, ()>(PhaseBError::RetainedRuntimeUnverified);
    let ghost exact = match result {
        RetainedFailure::CustodyLost => before is CustodyLost,
        RetainedFailure::Unavailable(text) => (before is RetryAfter || before is RetryNativeHomeAt) && text@ == "provider scope temporarily unavailable"@,
        RetainedFailure::Refused(text) => (before is Fatal || before is CreateCredentialExpiry) && text@ == "provider scope refused"@,
        RetainedFailure::RetainedRuntimeUnverified => before is RetainedRuntimeUnverified,
    };
    let ghost retry_text = match delay { RetainedFailure::Unavailable(text) => text@ == "provider scope temporarily unavailable"@, _ => false };
    let ghost fatal_text = match fatal { RetainedFailure::Refused(text) => text@ == "provider scope refused"@, _ => false };
    assert(exact && retry_text && fatal_text && unverified is RetainedRuntimeUnverified); // checks retained_scope_failure_rule with lifecycle_support::check_retained_scope_failure_rule in lifecycle_support::retained_scope_failure_rule
}

pub fn check_retained_provider_failure_rule(value: RetainedProviderFailure) {
    let result = retained_provider_failure(value);
    let stale = retained_provider_failure(RetainedProviderFailure::StaleFence);
    let no_authority = retained_provider_failure(RetainedProviderFailure::InputAuthorityUnavailable);
    let fatal = retained_provider_failure(RetainedProviderFailure::Other);
    let ghost exact = match value {
        RetainedProviderFailure::StaleFence => result is CustodyLost,
        RetainedProviderFailure::Other => result is Fatal,
        _ => result == PhaseBError::RetryAfter(1u64),
    };
    assert(exact && stale is CustodyLost && no_authority == PhaseBError::RetryAfter(1u64) && fatal is Fatal); // checks retained_provider_failure_rule with lifecycle_support::check_retained_provider_failure_rule in lifecycle_support::retained_provider_failure_rule
}
}
