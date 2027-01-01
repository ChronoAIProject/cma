use cma_core_store::sandbox_transactions::retirement_seal::rules::{
    retirement_credential_debt_route, retirement_debt_group_contains, retirement_home_release_expected,
    retirement_supplement_contains, retirement_supplement_key,
    RetirementCredentialDebtRoute, RetirementDebtIdentity, RetirementSealIdentity,
};
use cma_sandbox_domain::outbox_debt::{DebtRef, ExpectedDebtGroup, ExpectedDebtGroups};
use cma_types::operation_keys::CompensationDebtKind;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_group_uses_later_reference(key: &str) {
    let mut debts = Vec::new();
    debts.push(DebtRef {
        key: key.to_owned(),
        kind: CompensationDebtKind::CredentialRevoke,
        origin_fence: 8,
    });
    debts.push(DebtRef {
        key: key.to_owned(),
        kind: CompensationDebtKind::CredentialRevoke,
        origin_fence: 9,
    });
    assert(debts@.len() == 2);
    assert((debts@[1].key@, debts@[1].kind, debts@[1].origin_fence)
        == (key@, CompensationDebtKind::CredentialRevoke, 9u64));
    assert(exists|i: int| 0 <= i < debts@.len()
        && ((#[trigger] debts@[i]).key@, debts@[i].kind, debts@[i].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 9u64)) by {
        assert(0 <= 1 < debts@.len());
        assert((debts@[1].key@, debts@[1].kind, debts@[1].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 9u64));
    };
    assert forall|index: int| 0 <= index < debts@.len()
        implies (#[trigger] debts@[index]).origin_fence != 7 by {
        assert(index == 0 || index == 1);
    };
    let group = ExpectedDebtGroup::Debts { debts };
    let candidate = RetirementDebtIdentity {
        key,
        kind: CompensationDebtKind::CredentialRevoke,
        fence: Some(9),
    };
    let later = retirement_debt_group_contains(&group, candidate);
    let earlier = retirement_debt_group_contains(&group, RetirementDebtIdentity {
        fence: Some(8),
        ..candidate
    });
    let wrong_fence = retirement_debt_group_contains(&group, RetirementDebtIdentity {
        fence: Some(7),
        ..candidate
    });
    let ghost selected = match &group {
        ExpectedDebtGroup::Debts { debts } => debts@,
        ExpectedDebtGroup::NoEffect { .. } => Seq::<DebtRef>::empty(),
    };
    assert(exists |i: int| 0 <= i < selected.len()
        && ((#[trigger] selected[i]).key@, selected[i].kind, Some(selected[i].origin_fence))
            == (key@, CompensationDebtKind::CredentialRevoke, Some(9u64))) by {
        assert(0 <= 1 < selected.len());
        assert((selected[1].key@, selected[1].kind, selected[1].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 9u64));
    };

    assert(exists |i: int| 0 <= i < selected.len()
        && ((#[trigger] selected[i]).key@, selected[i].kind, Some(selected[i].origin_fence))
            == (key@, CompensationDebtKind::CredentialRevoke, Some(8u64))) by {
        assert(0 <= 0 < selected.len());
        assert((selected[0].key@, selected[0].kind, selected[0].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 8u64));
    };
    assert(later && earlier && !wrong_fence); // checks retirement_debt_group_contains_rule with retirement_group_client::check_group_uses_later_reference in retirement_seal::retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin
}

pub fn check_home_uses_only_home_group(key: &str) {
    let mut debts = Vec::new();
    debts.push(DebtRef {
        key: key.to_owned(),
        kind: CompensationDebtKind::HomeStorageRelease,
        origin_fence: 6,
    });
    assert(debts@.len() == 1);
    assert((debts@[0].key@, debts@[0].kind, debts@[0].origin_fence)
        == (key@, CompensationDebtKind::HomeStorageRelease, 6u64));
    assert(exists|i: int| 0 <= i < debts@.len()
        && ((#[trigger] debts@[i]).key@, debts@[i].kind, debts@[i].origin_fence)
            == (key@, CompensationDebtKind::HomeStorageRelease, 6u64)) by {
        assert(0 <= 0 < debts@.len());
        assert((debts@[0].key@, debts@[0].kind, debts@[0].origin_fence)
            == (key@, CompensationDebtKind::HomeStorageRelease, 6u64));
    };
    let home = ExpectedDebtGroup::Debts { debts };
    let groups = ExpectedDebtGroups {
        home,
        credential: ExpectedDebtGroup::NoEffect { evidence_id: key.to_owned() },
        channel: ExpectedDebtGroup::NoEffect { evidence_id: key.to_owned() },
    };
    let matched = retirement_home_release_expected(&groups, key, 6);
    let wrong = retirement_home_release_expected(&groups, key, 7);
    let ghost selected = match &groups.home {
        ExpectedDebtGroup::Debts { debts } => debts@,
        ExpectedDebtGroup::NoEffect { .. } => Seq::<DebtRef>::empty(),
    };
    assert(exists |i: int| 0 <= i < selected.len()
        && ((#[trigger] selected[i]).key@, selected[i].kind, Some(selected[i].origin_fence))
            == (key@, CompensationDebtKind::HomeStorageRelease, Some(6u64))) by {
        assert(0 <= 0 < selected.len());
        assert((selected[0].key@, selected[0].kind, selected[0].origin_fence)
            == (key@, CompensationDebtKind::HomeStorageRelease, 6u64));
    };

    assert(matched && !wrong); // checks retirement_home_release_expected_rule with retirement_group_client::check_home_uses_only_home_group in retirement_seal::retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin
}

pub fn check_credential_uses_exact_origin(key: &str) {
    let mut debts = Vec::new();
    debts.push(DebtRef {
        key: key.to_owned(),
        kind: CompensationDebtKind::CredentialRevoke,
        origin_fence: 8,
    });
    assert(debts@.len() == 1);
    assert((debts@[0].key@, debts@[0].kind, debts@[0].origin_fence)
        == (key@, CompensationDebtKind::CredentialRevoke, 8u64));
    assert(exists|i: int| 0 <= i < debts@.len()
        && ((#[trigger] debts@[i]).key@, debts@[i].kind, debts@[i].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 8u64)) by {
        assert(0 <= 0 < debts@.len());
        assert((debts@[0].key@, debts@[0].kind, debts@[0].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 8u64));
    };
    let groups = ExpectedDebtGroups {
        home: ExpectedDebtGroup::NoEffect { evidence_id: key.to_owned() },
        credential: ExpectedDebtGroup::Debts { debts },
        channel: ExpectedDebtGroup::NoEffect { evidence_id: key.to_owned() },
    };
    let candidate = RetirementDebtIdentity {
        key,
        kind: CompensationDebtKind::CredentialRevoke,
        fence: Some(8),
    };
    let sealed = RetirementSealIdentity {
        sandbox: key,
        owner: key,
        operation: key,
        fence: 8,
    };
    let replaced = RetirementSealIdentity { fence: 9, ..sealed };
    let other = RetirementDebtIdentity { fence: Some(9), ..candidate };
    let expected = retirement_credential_debt_route(&groups, candidate, sealed, Some(replaced));
    let supplement = retirement_credential_debt_route(&groups, other, sealed, Some(sealed));
    let refused = retirement_credential_debt_route(&groups, other, sealed, Some(replaced));
    let ghost selected = match &groups.credential {
        ExpectedDebtGroup::Debts { debts } => debts@,
        ExpectedDebtGroup::NoEffect { .. } => Seq::<DebtRef>::empty(),
    };
    assert(exists |i: int| 0 <= i < selected.len()
        && ((#[trigger] selected[i]).key@, selected[i].kind, Some(selected[i].origin_fence))
            == (key@, CompensationDebtKind::CredentialRevoke, Some(8u64))) by {
        assert(0 <= 0 < selected.len());
        assert((selected[0].key@, selected[0].kind, selected[0].origin_fence)
            == (key@, CompensationDebtKind::CredentialRevoke, 8u64));
    };

    let ghost routes_are_exact = expected == RetirementCredentialDebtRoute::Expected
        && supplement == RetirementCredentialDebtRoute::ReadSupplement
        && refused == RetirementCredentialDebtRoute::Refuse;
    assert(routes_are_exact); // checks retirement_credential_debt_route_rule with retirement_group_client::check_credential_uses_exact_origin in retirement_seal::retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin
}


pub fn check_supplement_ignores_nonstring_entries() {
    proof {
        reveal_strlit("stale");
        reveal_strlit("accepted");
    }
    let without_match = [None, Some("stale")];
    let with_match = [None, Some("stale"), Some("accepted")];
    let early_match = [Some("accepted"), None, Some("stale")];
    let expected =
        #[verus_spec(found: bool => ensures found == (entry is Some && entry->0@ == "accepted"@))]
        |entry: &Option<&str>| retirement_supplement_key(*entry, "accepted");
    let refused = retirement_supplement_contains(&without_match, expected);
    let accepted = retirement_supplement_contains(&with_match, expected);
    let early = retirement_supplement_contains(&early_match, expected);
    assert(expected.ensures((&early_match@[0],), true));
    assert(expected.ensures((&with_match@[2],), true));
    assert(exists|i: int| 0 <= i < with_match@.len()
        && #[trigger] expected.ensures((&with_match@[i],), true)) by {
        assert(expected.ensures((&with_match@[2],), true));
    };
    assert forall|i: int| 0 <= i < without_match@.len()
        implies !(#[trigger] expected.ensures((&without_match@[i],), true)) by {
        assert(i == 0 || i == 1);
    };
    assert(!refused && accepted && early); // checks retirement_supplement_contains_rule with retirement_group_client::check_supplement_ignores_nonstring_entries in retirement_seal::retirement_debt_groups_keep_late_members_and_check_the_exact_supplement_origin
}

#[allow(unused_imports)]
use cma_core_store::sandbox_transactions::retirement_seal::rules::*;

/// The same inputs have one answer.
proof fn retirement_supplement_contains_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(
    keys: &'a [T], matches_key: F, one: bool, other: bool,
)
    requires
        supplement_answers(keys, matches_key),
        retirement_supplement_contains_rule(keys, matches_key, one),
        retirement_supplement_contains_rule(keys, matches_key, other),
    ensures
        one == other,
{
}

}
