use cma_access::inventory_rules::{
    inventory_checks_accepted, inventory_checks_answer_once, inventory_grant, inventory_grants,
    inventory_needs_discovery, inventory_subjects, ordered_inventory_checks,
    require_inventory_pairs,
};
use cma_types::{resource_access::MembershipError, Capability};
use vstd::prelude::*;

verus! {

pub fn check_ordered_inventory_checks(a: u64, b: u64) {
    let pair: &[u64] = &[a, b];
    proof { assert(pair@ =~= seq![a, b]); }
    let refuse_first = |index: usize, value: &u64|
        -> (out: Result<(), u64>)
        ensures out == if index == 0 { Err(*value) } else { Ok(()) }
    {
        if index == 0 { Err(*value) } else { Ok(()) }
    };
    let out = require_inventory_pairs(pair, refuse_first);
    proof {
        assert forall |i: usize, result: Result<(), u64>|
            i < pair@.len() && #[trigger] refuse_first.ensures((i, &pair@[i as int]), result)
            implies result == if i == 0 { Err(a) } else { Ok(()) } by {
            assert(pair@[0] == a);
        };
        assert(!refuse_first.ensures((0usize, &pair@[0]), Ok(())));
        if out is Err {
            let error = out->Err_0;
            let first = choose |first: usize| first < pair@.len()
                && #[trigger] refuse_first.ensures((first, &pair@[first as int]), Err(error));
            assert(first == 0);
        }
    }
    assert(out == Err(a)); // checks ordered_inventory_checks with inventory_client::check_ordered_inventory_checks in membership_reads::inventory_recheck_preserves_the_first_refusal_and_call_order
    let empty: &[u64] = &[];
    assert(empty@.len() == 0);
    let accepted = require_inventory_pairs(empty, refuse_first);
    assert(accepted is Ok);
}

pub fn a_first_refusal_leaves_later_pairs_unread() {
    let pairs: &[u64] = &[7, 8];
    proof { assert(pairs@ =~= seq![7u64, 8u64]); }
    let first_only = |index: usize, pair: &u64| -> (out: Result<(), u64>)
        requires index == 0
        ensures out == Err(*pair)
    { Err(*pair) };
    proof {
        assert(!first_only.ensures((0usize, &pairs@[0]), Ok(())));
        assert forall |i: usize| i < pairs@.len()
            && #[trigger] inventory_checks_accepted(pairs, first_only, i as int)
            implies i == 0 by {
            if i != 0 {
                assert(first_only.ensures((0usize, &pairs@[0]), Ok(())));
            }
        }
    }
    let refused = require_inventory_pairs(pairs, first_only);
    assert(refused == Err(7));
}

proof fn require_inventory_pairs_has_one_answer<'a, T, E, F: Fn(usize, &'a T) -> Result<(), E>>(
    pairs: &'a [T], check: F, one: Result<(), E>, other: Result<(), E>,
)
    requires
        inventory_checks_answer_once(pairs, check),
        ordered_inventory_checks(pairs, check, one),
        ordered_inventory_checks(pairs, check, other),
    ensures
        one == other,
{
    match (one, other) {
        (Ok(first), Ok(second)) => {
            assert(one == Ok(first));
            assert(other == Ok(second));
            assert(first == ());
            assert(second == ());
        },
        _ => {
            let (first_result, second_result) = if one is Err { (one, other) } else { (other, one) };
            assert(first_result is Err);
            assert(ordered_inventory_checks(pairs, check, first_result));
            assert(ordered_inventory_checks(pairs, check, second_result));
            let error = first_result->Err_0;
            let first = choose |i: usize| i < pairs@.len()
                && #[trigger] check.ensures((i, &pairs@[i as int]), Err(error))
                && inventory_checks_accepted(pairs, check, i as int);
            if let Ok(()) = second_result {
                assert(inventory_checks_accepted(pairs, check, pairs@.len() as int));
                assert(check.ensures((first, &pairs@[first as int]), Ok(())));
                assert(check.ensures((first, &pairs@[first as int]), Err(error)));
            } else {
                let alternative = second_result->Err_0;
                let second = choose |i: usize| i < pairs@.len()
                    && #[trigger] check.ensures((i, &pairs@[i as int]), Err(alternative))
                    && inventory_checks_accepted(pairs, check, i as int);
                if first < second {
                    assert(check.ensures((first, &pairs@[first as int]), Ok(())));
                    assert(check.ensures((first, &pairs@[first as int]), Err(error)));
                } else if second < first {
                    assert(check.ensures((second, &pairs@[second as int]), Ok(())));
                    assert(check.ensures((second, &pairs@[second as int]), Err(alternative)));
                } else {
                    assert(check.ensures((first, &pairs@[first as int]), Err(error)));
                    assert(check.ensures((first, &pairs@[first as int]), Err(alternative)));
                }
            }
        }
    }
}

pub fn check_inventory_lookup_source(explicit: Option<&str>) {
    let needed = inventory_needs_discovery(explicit);
    assert(explicit.is_some() ==> !needed); // checks inventory_lookup_source with inventory_client::check_inventory_lookup_source in membership_reads::inventory_uses_only_the_explicit_organization
    let missing = inventory_needs_discovery(None);
    assert(missing);
    let selected = inventory_needs_discovery(Some("explicit"));
    assert(!selected);
}

pub fn check_inventory_subjects_result(discovered: &[&str]) {
    proof {
        reveal_strlit("x");
        reveal_strlit("");
        assert("x"@ =~= seq!['x']);
        assert(vstd::utf8::encode_utf8(seq!['x']).len() == 1) by (compute);
        assert(!'x'.is_whitespace());
    }
    let selected = inventory_subjects(Some("x"), discovered);
    assert(selected.is_ok() && selected.unwrap()@ =~= seq!["x"]); // checks inventory_subjects_result with inventory_client::check_inventory_subjects_result in membership_reads::inventory_uses_only_the_explicit_organization
    let invalid = inventory_subjects(None, &["x", ""]);
    assert(invalid == Err(MembershipError::InvalidEvidence));
}

pub fn check_inventory_grant_result(lookup: Capability, providers: &[Vec<Capability>]) {
    let retained = inventory_grant(providers, lookup);
    assert(retained ==> forall |i: int| 0 <= i < providers@.len() ==> (#[trigger] providers@[i])@.contains(lookup)); // checks inventory_grant_result with inventory_client::check_inventory_grant_result in membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    let none: Vec<Capability> = Vec::new();
    let providers: &[Vec<Capability>] = &[none];
    let refused = inventory_grant(providers, Capability::UseOwnSandboxes);
    assert(!refused);
    let eligible = inventory_grant(&[], Capability::UseOwnSandboxes);
    assert(eligible);
}

pub fn check_inventory_grants_result(requested: &[Capability], providers: &[Vec<Capability>]) {
    let retained = inventory_grants(requested, providers);
    assert(forall |capability: Capability| #[trigger] retained@.contains(capability) ==> requested@.contains(capability)); // checks inventory_grants_result with inventory_client::check_inventory_grants_result in membership_reads::inventory_exposes_only_the_intersection_of_fresh_authority
    let selected = inventory_grants(&[Capability::UseOwnSandboxes], &[]);
    assert(selected@.contains(Capability::UseOwnSandboxes));
    assert(!selected@.contains(Capability::ReadAllSandboxes));
}


}
