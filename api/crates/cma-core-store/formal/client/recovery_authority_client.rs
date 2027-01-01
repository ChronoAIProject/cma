use cma_core_store::agent_capacity_recovery::authority::rules::*;
use vstd::prelude::*;

verus! {

fn a_recovery_needs_the_whole_lineage() {
    let whole = whole_lineage(Some(1u8), Some(2u16), Some(3u32));
    let no_agent = whole_lineage(None::<u8>, Some(2u16), Some(3u32));
    let no_workspace = whole_lineage(Some(1u8), None::<u16>, Some(3u32));
    let no_worktree = whole_lineage(Some(1u8), Some(2u16), None::<u32>);
    assert(whole == Some((1u8, 2u16, 3u32)) && no_agent is None && no_workspace is None && no_worktree is None); // checks recovery_lineage_rule with recovery_authority_client::a_recovery_needs_the_whole_lineage in recovery_authority::a_recovery_needs_the_whole_lineage
}

fn a_policy_must_stay_as_it_was<'a>(old: &'a u64, new: &'a u64) {
    let yes = |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures same { true };
    let no = |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures !same { false };
    let kept = policy_unchanged(Some(new), Some(old), yes);
    let changed = policy_unchanged(Some(new), Some(old), no);
    let absent = policy_unchanged(None, None, no);
    let added = policy_unchanged(Some(new), None, yes);
    let removed = policy_unchanged(None, Some(old), yes);
    assert(kept && !changed && absent && !added && !removed); // checks recovery_policy_rule with recovery_authority_client::a_policy_must_stay_as_it_was in recovery_authority::a_policy_must_stay_as_it_was
}

fn a_decision_holds_only_for_the_same_access<'a>(scope: &'a u64, lineage: &'a u32, shares: &'a u16) {
    let access = || -> (made: Access<'a, u64, u32, u16>) ensures made.scope == scope, made.lineage == lineage, made.shares == shares { Access { scope, lineage, shares } };
    let kept = access_unchanged(access(), access(), |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures same { true }, |_a: &'a u32, _b: &'a u32| -> (same: bool) ensures same { true }, |_a: &'a u16, _b: &'a u16| -> (same: bool) ensures same { true });
    let moved = access_unchanged(access(), access(), |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures !same { false }, |_a: &'a u32, _b: &'a u32| -> (same: bool) ensures same { true }, |_a: &'a u16, _b: &'a u16| -> (same: bool) ensures same { true });
    let replaced = access_unchanged(access(), access(), |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures same { true }, |_a: &'a u32, _b: &'a u32| -> (same: bool) ensures !same { false }, |_a: &'a u16, _b: &'a u16| -> (same: bool) ensures same { true });
    let shared = access_unchanged(access(), access(), |_a: &'a u64, _b: &'a u64| -> (same: bool) ensures same { true }, |_a: &'a u32, _b: &'a u32| -> (same: bool) ensures same { true }, |_a: &'a u16, _b: &'a u16| -> (same: bool) ensures !same { false });
    assert(kept && !moved && !replaced && !shared); // checks recovery_access_rule with recovery_authority_client::a_decision_holds_only_for_the_same_access in recovery_authority::a_decision_holds_only_for_the_same_access
}

} // verus!
