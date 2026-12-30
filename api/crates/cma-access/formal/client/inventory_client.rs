use cma_access::inventory_rules::{
    inventory_grant, inventory_grants, inventory_needs_discovery, inventory_subjects,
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
    let permit = |_: usize, _: &u64| -> (out: Result<(), u64>) ensures out == Ok(()) { Ok(()) };
    let accepted = require_inventory_pairs(pair, permit);
    proof {
        if accepted is Err {
            let error = accepted->Err_0;
            let first = choose |first: usize| first < pair@.len()
                && #[trigger] permit.ensures((first, &pair@[first as int]), Err(error));
            assert(!permit.ensures((first, &pair@[first as int]), Err(error)));
        }
    }
    assert(accepted == Ok(()));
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
    let selected = inventory_subjects(Some("org"), discovered);
    proof { reveal_strlit("org"); }
    assert(selected.is_ok() && selected.unwrap()@ =~= seq!["org"]); // checks inventory_subjects_result with inventory_client::check_inventory_subjects_result in membership_reads::inventory_uses_only_the_explicit_organization
    proof { reveal_strlit(""); }
    let invalid = inventory_subjects(None, &["org", ""]);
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
