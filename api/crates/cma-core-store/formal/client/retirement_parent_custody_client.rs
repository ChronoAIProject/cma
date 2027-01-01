use cma_core_store::sandbox_storage::retirement_parent_custody::rules::*;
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
    let unchanged = credential_custody(&8u64, &8u64, settle, equal);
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
    let free = parent_custody(None::<&u64>, &parent, &(6u64, 7u64, 8u64), matches, lifecycle, credential);
    let stale = parent_custody(Some(&6u64), &parent, &(6u64, 2u64, 3u64), matches, lifecycle, credential);
    let moved = parent_custody(Some(&1u64), &parent, &(6u64, 2u64, 3u64), matches, lifecycle, credential);
    let cycle = parent_custody(Some(&1u64), &parent, &(1u64, 7u64, 3u64), matches, lifecycle, credential);
    let key = parent_custody(Some(&1u64), &parent, &(1u64, 2u64, 8u64), matches, lifecycle, credential);
    let ghost exact = same is Ok && free is Ok && stale is Err && moved is Err && cycle is Err && key is Err;
    assert(exact); // checks parent_custody_rule with retirement_parent_custody_client::check_parent_custody in retirement_parent_custody::an_admitted_action_pins_both_parents_lifecycle_and_credential
}

}
