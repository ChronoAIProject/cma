use cma_core_store::sandbox_storage::retirement_parent_custody::rules::*;
use cma_types::operation_keys::CompensationDebtKind;
use vstd::prelude::*;

verus! {

pub fn check_settled_credential(retained: u64, delivered: bool) {
    let mut debt = Vec::new();
    debt.push(9u64);
    let settled = settled_credential(CredentialCustody {
        retained, delivered, current: Some(4u64), pending: Some(5u64), revoke_debt: debt,
    });
    let example = settled_credential(CredentialCustody {
        retained: 7u64, delivered: true, current: Some(4u64), pending: None, revoke_debt: Vec::<u64>::new(),
    });
    let ghost cleared = settled.retained == retained && settled.current is None && settled.pending is None
        && !settled.delivered && settled.revoke_debt@ =~= Seq::<u64>::empty()
        && example.retained == 7 && !example.delivered && example.current is None;
    assert(cleared); // checks settled_credential_rule with retirement_parent_custody_client::check_settled_credential in retirement_parent_custody::settlement_clears_authority_delivery_and_debt_only
}

pub fn check_credential_custody() {
    let equal = |left: &u64, right: &u64| -> (same: bool)
        ensures same == (*left == *right)
    { *left == *right };
    let settle = |current: &u64| -> (settled: u64)
        ensures settled == 0
    { 0u64 };
    let unchanged = credential_custody(&8u64, &8u64, |current: &u64| -> u64 requires false, { 0u64 }, equal);
    let settled = credential_custody(&8u64, &0u64, settle, equal);
    let new_authority = credential_custody(&8u64, &9u64, settle, equal);
    assert(unchanged && settled && !new_authority); // checks credential_custody_rule with retirement_parent_custody_client::check_credential_custody in retirement_parent_custody::only_the_unchanged_or_settled_credential_passes
}

pub fn check_parent_custody() {
    // A parent here is (binding, lifecycle, credential) and the action pins the binding.
    let matches = |action: &u64, parent: &(u64, u64, u64)| -> (same: bool)
        ensures same == (*action == parent.0)
    { *action == parent.0 };
    let lifecycle = |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> (same: bool)
        ensures same == (left.1 == right.1)
    { left.1 == right.1 };
    let credential = |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> (same: bool)
        ensures same == (left.2 == right.2)
    { left.2 == right.2 };
    let parent = (1u64, 2u64, 3u64);
    let same = parent_custody(Some(&1u64), &parent, &(1u64, 2u64, 3u64), matches, lifecycle, credential);
    let free = parent_custody(None::<&u64>, &parent, &(6u64, 7u64, 8u64),
        |action: &u64, parent: &(u64, u64, u64)| -> bool requires false, { true },
        |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> bool requires false, { true },
        |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> bool requires false, { true });
    let stale = parent_custody(Some(&6u64), &parent, &(6u64, 2u64, 3u64), matches, lifecycle, credential);
    let moved = parent_custody(Some(&1u64), &parent, &(6u64, 2u64, 3u64), matches,
        |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> bool requires false, { true },
        |left: &(u64, u64, u64), right: &(u64, u64, u64)| -> bool requires false, { true });
    let cycle = parent_custody(Some(&1u64), &parent, &(1u64, 7u64, 3u64), matches, lifecycle, credential);
    let key = parent_custody(Some(&1u64), &parent, &(1u64, 2u64, 8u64), matches, lifecycle, credential);
    let ghost exact = same is Ok && free is Ok && stale is Err && moved is Err && cycle is Err && key is Err;
    assert(exact); // checks parent_custody_rule with retirement_parent_custody_client::check_parent_custody in retirement_parent_custody::an_admitted_action_pins_both_parents_lifecycle_and_credential
}

/// The same two credentials have one answer.
proof fn a_credential_has_one_answer<C, S: FnOnce(&C) -> C, F: Fn(&C, &C) -> bool>(
    current: &C, next: &C, settle: S, equal: F, one: bool, other: bool,
)
    requires
        credential_answers(current, next, settle, equal),
        credential_custody_rule(current, next, settle, equal, one),
        credential_custody_rule(current, next, settle, equal, other),
    ensures
        one == other,
{
}

/// The same action and parents have one answer.
proof fn two_parents_have_one_answer<A, P, M: Fn(&A, &P) -> bool, L: Fn(&P, &P) -> bool, C: Fn(&P, &P) -> bool>(
    action: Option<&A>, current: &P, next: &P, matches: M, same_lifecycle: L, keeps_credential: C, one: Result<(), ChangedCustody>, other: Result<(), ChangedCustody>,
)
    requires
        parent_answers(action, current, next, matches, same_lifecycle, keeps_credential),
        parent_custody_rule(action, current, next, matches, same_lifecycle, keeps_credential, one),
        parent_custody_rule(action, current, next, matches, same_lifecycle, keeps_credential, other),
    ensures
        one == other,
{
    match (one, other) {
        (Ok(one), Ok(other)) => assert(one == other),
        (Err(one), Err(other)) => assert(one == other),
        _ => {},
    }
}


pub fn check_home_history_covers() {
    let matches = |entry: &u64, target: &u64| -> (covered: bool)
        ensures covered == (*entry == *target)
    { *entry == *target };
    let target = 9u64;
    let empty: &[u64] = &[];
    let sole_match: &[u64] = &[9u64];
    let no_match: &[u64] = &[1u64, 2u64, 3u64];
    let first_match: &[u64] = &[9u64, 1u64, 2u64];
    let last_match: &[u64] = &[1u64, 2u64, 9u64];
    let absent = home_history_covers(empty, &target, matches);
    let single = home_history_covers(sole_match, &target, matches);
    let many = home_history_covers(no_match, &target, matches);
    let early = home_history_covers(first_match, &target, matches);
    let late = home_history_covers(last_match, &target, matches);
    proof! {
        assert(home_payload_matches(sole_match, &target, matches, 0));
        assert(home_payload_matches(first_match, &target, matches, 0));
        assert(home_payload_matches(last_match, &target, matches, 2));
        assert forall |i: int| 0 <= i < no_match@.len()
            implies !(#[trigger] home_payload_matches(no_match, &target, matches, i)) by {
            assert(i == 0 || i == 1 || i == 2);
        }
    }
    assert(!absent && single && !many && early && late); // checks home_history_coverage_rule with retirement_parent_custody_client::check_home_history_covers in retirement_parent_custody::home_history_uses_each_payload_until_the_first_match
}

proof fn the_same_home_history_has_one_answer<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    payloads: &'a [P], target: &'a T, covers: F, one: bool, other: bool,
)
    requires
        home_history_answers(payloads, target, covers),
        home_history_coverage_rule(payloads, target, covers, one),
        home_history_coverage_rule(payloads, target, covers, other),
    ensures one == other,
{
}

pub fn check_home_release_pending() {
    let same = |entry: &u64, target: &u64| -> (matches: bool)
        ensures matches == (*entry == *target)
    { *entry == *target };
    let target = 9u64;
    let empty: &[u64] = &[];
    let first_match: &[u64] = &[9u64, 1u64];
    let last_match: &[u64] = &[1u64, 2u64, 9u64];
    let no_match: &[u64] = &[1u64, 2u64];
    let pending = home_release_pending(false, empty, &target, no_match, same, same);
    let legacy = home_release_pending(true, empty, &target, empty, same, same);
    let retained = home_release_pending(false, first_match, &target, empty, same, same);
    let duplicate = home_release_pending(false, no_match, &target, last_match, same, same);
    proof! {
        assert(home_payload_matches(first_match, &target, same, 0));
        assert(home_payload_matches(last_match, &target, same, 2));
        assert forall |i: int| 0 <= i < no_match@.len()
            implies !(#[trigger] home_payload_matches(no_match, &target, same, i)) by {
            assert(i == 0 || i == 1);
        }
    }
    assert(pending && !legacy && !retained && !duplicate); // checks home_release_pending_rule with retirement_parent_custody_client::check_home_release_pending in retirement_parent_custody::home_release_uses_legacy_history_and_queued_targets_in_order
}

proof fn the_same_home_release_evidence_has_one_answer<'a, P, T, C: Fn(&'a P, &'a T) -> bool, E: Fn(&'a T, &'a T) -> bool>(
    prior_home: bool, history: &'a [P], target: &'a T, unpaid: &'a [T], covers: C, same_target: E, one: bool, other: bool,
)
    requires
        home_release_answers(prior_home, history, target, unpaid, covers, same_target),
        home_release_pending_rule(prior_home, history, target, unpaid, covers, same_target, one),
        home_release_pending_rule(prior_home, history, target, unpaid, covers, same_target, other),
    ensures one == other,
{
}

pub fn check_retirement_debt_expectation() {
    use CompensationDebtKind::{ChannelUnbind, HomeStorageRelease};
    let old = RetirementDebtReference { key: "older", kind: HomeStorageRelease, origin_fence: 2 };
    let accepted = RetirementDebtReference { key: "admitted", kind: HomeStorageRelease, origin_fence: 7 };
    let wrong_fence = RetirementDebtReference { origin_fence: 6, ..accepted };
    let wrong_kind = RetirementDebtReference { kind: ChannelUnbind, ..accepted };
    let check = |references: &[RetirementDebtReference<'_>]| -> (valid: bool)
        ensures valid == retirement_debt_expectation_rule(RetirementDebtExpectation::Debts {
            references, kind: HomeStorageRelease, admitted_key: "admitted", admitted_fence: 7,
        })
    {
        retirement_debt_expectation_valid(RetirementDebtExpectation::Debts {
            references, kind: HomeStorageRelease, admitted_key: "admitted", admitted_fence: 7,
        })
    };
    let empty = check(&[]);
    let single = check(&[accepted]);
    let many = check(&[old, accepted]);
    let repeated = check(&[old, accepted, old]);
    let early = check(&[wrong_kind, old]);
    let late = check(&[old, wrong_fence]);
    let exact = retirement_debt_expectation_valid(RetirementDebtExpectation::NoEffect {
        observed: "exact", expected: "exact",
    });
    let forged = retirement_debt_expectation_valid(RetirementDebtExpectation::NoEffect {
        observed: "stale", expected: "exact",
    });
    assert(!empty && single && many && !repeated && !early && !late && exact && !forged); // checks retirement_debt_expectation_rule with retirement_parent_custody_client::check_retirement_debt_expectation in retirement_parent_custody::retirement_debt_expectations_require_every_original_reference
}


pub fn check_retirement_debt_groups() {
    use CompensationDebtKind::{ChannelUnbind, CredentialRevoke, HomeStorageRelease, PoolClaimCleanup};
    let validate = |group: &CompensationDebtKind, kind: CompensationDebtKind| -> (valid: bool)
        ensures valid == (*group == kind)
    {
        matches!((*group, kind), (CredentialRevoke, CredentialRevoke)
            | (ChannelUnbind, ChannelUnbind) | (HomeStorageRelease, HomeStorageRelease)
            | (PoolClaimCleanup, PoolClaimCleanup))
    };
    let all = retirement_debt_groups_valid(&CredentialRevoke, &ChannelUnbind, &HomeStorageRelease, validate);
    let first_wrong = retirement_debt_groups_valid(&PoolClaimCleanup, &ChannelUnbind, &HomeStorageRelease, validate);
    let last_wrong = retirement_debt_groups_valid(&CredentialRevoke, &ChannelUnbind, &PoolClaimCleanup, validate);
    assert(all && !first_wrong && !last_wrong); // checks retirement_debt_groups_rule with retirement_parent_custody_client::check_retirement_debt_groups in retirement_parent_custody::retirement_groups_stop_at_the_first_refusal
}

proof fn the_same_retirement_groups_have_one_answer<'a, G, F: Fn(&'a G, CompensationDebtKind) -> bool>(
    credential: &'a G, channel: &'a G, home: &'a G, validate: F, one: bool, other: bool,
)
    requires
        one == retirement_debt_groups_rule(credential, channel, home, validate),
        other == retirement_debt_groups_rule(credential, channel, home, validate),
    ensures one == other,
{
}

pub fn check_dispatched_home_history() {
    let covers = |entry: &u64, target: &u64| -> (covered: bool)
        ensures covered == (*entry == *target)
    { *entry == *target };
    let target = 9u64;
    let empty: &[u64] = &[];
    let unrelated: &[u64] = &[1u64];
    let matching: &[u64] = &[1u64, 9u64];
    let provisioning = dispatched_home_history_allows_release(Some("provisioning"), empty, &target, covers);
    let failed_empty = dispatched_home_history_allows_release(Some("failed"), empty, &target, covers);
    let failed_unrelated = dispatched_home_history_allows_release(Some("failed"), unrelated, &target, covers);
    let failed_matching = dispatched_home_history_allows_release(Some("failed"), matching, &target, covers);
    let invalid = dispatched_home_history_allows_release(Some("ready"), matching, &target, covers);
    let missing = dispatched_home_history_allows_release(None, matching, &target, covers);
    proof! {
        reveal_strlit("provisioning");
        reveal_strlit("failed");
        reveal_strlit("ready");
        assert(home_payload_matches(matching, &target, covers, 1));
        assert forall |i: int| 0 <= i < unrelated@.len()
            implies !(#[trigger] home_payload_matches(unrelated, &target, covers, i)) by {
            assert(i == 0);
        }
    }
    assert(provisioning && !failed_empty && !failed_unrelated && failed_matching && !invalid && !missing); // checks dispatched_home_history_rule with retirement_parent_custody_client::check_dispatched_home_history in retirement_parent_custody::dispatched_home_history_depends_on_the_original_status
}

proof fn the_same_dispatched_home_history_has_one_answer<'a, P, T, F: Fn(&'a P, &'a T) -> bool>(
    status: Option<&str>,
    history: &'a [P],
    target: &'a T,
    covers: F,
    one: bool,
    other: bool,
)
    requires
        dispatched_home_history_answers(status, history, target, covers),
        dispatched_home_history_rule(status, history, target, covers, one),
        dispatched_home_history_rule(status, history, target, covers, other),
    ensures one == other,
{
}

}
