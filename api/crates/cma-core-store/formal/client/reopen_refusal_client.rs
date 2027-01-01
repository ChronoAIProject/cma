use cma_core_store::lifecycle_transaction::reopen_refusal_rules::{
    refusal_lane, refusal_member_needed, refusal_owner_fence, refusal_owner_named,
    refused_agent_unchanged, refused_checkpoint_kept, RefusalLane, RefusalOwner,
};
use cma_core_store::lifecycle_transaction::reopen_refusal_rules::{member_separate, refusal_lane_rule, refusal_member_needed_rule, refused_checkpoint_kept_rule};
use vstd::prelude::*;

verus! {
    pub fn only_a_started_owner_of_this_agent_counts() {
        proof {
            reveal_strlit("a1");
            reveal_strlit("a2");
            assert("a1"@[1] != "a2"@[1]);
        }
        let named = refusal_owner_named("a1", "a1", 1);
        let foreign = refusal_owner_named("a2", "a1", 1);
        let unstarted = refusal_owner_named("a1", "a1", 0);
        assert(named && !foreign && !unstarted); // checks refusal_owner_named_rule with reopen_refusal_client::only_a_started_owner_of_this_agent_counts in reopen_refusal::only_a_started_owner_of_this_agent_counts
    }

    pub fn a_separate_member_is_admitted_once(separate: bool, admitted: bool) {
        proof {
            reveal_strlit("a1");
            reveal_strlit("a2");
            assert("a1"@[1] != "a2"@[1]);
        }
        let owner = RefusalOwner { agent: "a1", member: "m1", epoch: 1 };
        let own = refusal_member_needed(Some(owner), "a1", |member: &str| -> (found: bool) ensures found == separate, { separate }, |member: &str| -> (found: bool) ensures found == admitted, { admitted });
        let shared = refusal_member_needed(Some(owner), "a1", |member: &str| -> (found: bool) ensures !found, { false }, |member: &str| -> (found: bool) requires false, { false });
        let foreign = refusal_member_needed(Some(owner), "a2", |member: &str| -> (found: bool) ensures found, { true }, |member: &str| -> (found: bool) ensures !found, { false });
        let unowned = refusal_member_needed(None, "a1", |member: &str| -> (found: bool) requires false, { true }, |member: &str| -> (found: bool) requires false, { false });
        let ghost exact = (own is Some) == (separate && !admitted) && (own is Some ==> own->0 == owner.member)
            && shared is None && foreign is None && unowned is None;
        assert(exact); // checks refusal_member_needed_rule with reopen_refusal_client::a_separate_member_is_admitted_once in reopen_refusal::a_separate_member_is_admitted_before_the_lane
    }

    pub fn a_lane_holds_only_the_admitted_release() {
        proof {
            reveal_strlit("v1");
            reveal_strlit("v2");
            assert("v1"@[1] != "v2"@[1]);
        }
        let unrecorded = refusal_lane(false, None::<u8>, None::<u8>, |lane: u8, release: u8| -> (found: Option<&'static str>) requires false, { None }, None);
        let held = refusal_lane(true, Some(3u8), Some(4u8), |lane: u8, release: u8| -> (found: Option<&'static str>) requires lane == 4 && release == 3 ensures found == Some("v2"), { Some("v2") }, Some("v2"));
        let older = refusal_lane(true, Some(3u8), Some(4u8), |lane: u8, release: u8| -> (found: Option<&'static str>) ensures found == Some("v1"), { Some("v1") }, Some("v2"));
        let empty = refusal_lane(true, Some(3u8), Some(4u8), |lane: u8, release: u8| -> (found: Option<&'static str>) ensures found is None, { None }, Some("v2"));
        let unadmitted = refusal_lane(true, Some(3u8), Some(4u8), |lane: u8, release: u8| -> (found: Option<&'static str>) ensures found == Some("v2"), { Some("v2") }, None);
        let uncaptured = refusal_lane(true, None::<u8>, Some(4u8), |lane: u8, release: u8| -> (found: Option<&'static str>) requires false, { None }, Some("v2"));
        let unmanaged = refusal_lane(true, Some(3u8), None::<u8>, |lane: u8, release: u8| -> (found: Option<&'static str>) requires false, { None }, Some("v2"));
        let ghost exact = unrecorded is Unrecorded && held == RefusalLane::<u8, u8>::Hold(3u8, 4u8) && older is Stale && empty is Stale
            && unadmitted is Stale && uncaptured is Stale && unmanaged is Stale;
        assert(exact); // checks refusal_lane_rule with reopen_refusal_client::a_lane_holds_only_the_admitted_release in reopen_refusal::a_lane_holds_only_the_admitted_release
    }

    pub fn a_refusal_keeps_its_checkpoint(stored: u64, refused: u64) {
        let both = refused_checkpoint_kept(Some(stored), Some(refused), |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r });
        let neither = refused_checkpoint_kept(None::<u64>, None::<u64>, |l: u64, r: u64| -> (same: bool) requires false, { false });
        let gone = refused_checkpoint_kept(None::<u64>, Some(refused), |l: u64, r: u64| -> (same: bool) requires false, { true });
        let added = refused_checkpoint_kept(Some(stored), None::<u64>, |l: u64, r: u64| -> (same: bool) requires false, { true });
        let ghost exact = both == (stored == refused) && neither && !gone && !added;
        assert(exact); // checks refused_checkpoint_kept_rule with reopen_refusal_client::a_refusal_keeps_its_checkpoint in reopen_refusal::a_changed_agent_ends_the_refusal
    }

    pub fn an_owner_is_fenced_exactly_where_owners_are_recorded() {
        let fenced = refusal_owner_fence(true, Some(true));
        let unnamed = refusal_owner_fence(true, Some(false));
        let missing = refusal_owner_fence(true, None);
        let unowned = refusal_owner_fence(false, None);
        let unexpected = refusal_owner_fence(false, Some(true));
        let ghost exact = fenced is Fence && unnamed is Stale && missing is Stale
            && unowned is Unowned && unexpected is Stale;
        assert(exact); // checks refusal_owner_fence_rule with reopen_refusal_client::an_owner_is_fenced_exactly_where_owners_are_recorded in reopen_refusal::an_owner_is_fenced_exactly_where_owners_are_recorded
    }

    pub fn a_changed_agent_ends_the_refusal() {
        proof {
            reveal_strlit("s1");
            reveal_strlit("s2");
            assert("s1"@[1] != "s2"@[1]);
        }
        let same = refused_agent_unchanged("s1", "s1", 4, 4);
        let moved = refused_agent_unchanged("s2", "s1", 4, 4);
        let newer = refused_agent_unchanged("s1", "s1", 5, 4);
        assert(same && !moved && !newer); // checks refused_agent_unchanged_rule with reopen_refusal_client::a_changed_agent_ends_the_refusal in reopen_refusal::a_changed_agent_ends_the_refusal
    }

    proof fn refusal_member_needed_has_one_answer<'a, F: FnOnce(&'a str) -> bool, G: FnOnce(&'a str) -> bool>(
        owner: Option<RefusalOwner<'a>>, refused_agent: &str, separate: F, admitted: G,
        one: Option<&'a str>, other: Option<&'a str>,
    )
        requires
            owner matches Some(owner) ==> cma_core_store::rules::answers_one_result_to(separate, owner.member) && (member_separate(separate, owner.member) ==> cma_core_store::rules::answers_one_result_to(admitted, owner.member)),
            refusal_member_needed_rule(owner, refused_agent, separate, admitted, one),
            refusal_member_needed_rule(owner, refused_agent, separate, admitted, other),
        ensures
            one == other,
    {
    }

    proof fn refusal_lane_has_one_answer<'a, L, R, F: FnOnce(L, R) -> Option<&'a str>>(
        records_lanes: bool, captured: Option<R>, managed: Option<L>, version: F, target: Option<&str>,
        one: RefusalLane<L, R>, other: RefusalLane<L, R>,
    )
        requires
            captured is Some && managed is Some ==> cma_core_store::rules::answers_one_result_for(version, managed->0, captured->0),
            refusal_lane_rule(records_lanes, captured, managed, version, target, one),
            refusal_lane_rule(records_lanes, captured, managed, version, target, other),
        ensures
            one == other,
    {
    }

    proof fn refused_checkpoint_kept_has_one_answer<T, F: FnOnce(T, T) -> bool>(
        stored: Option<T>, refused: Option<T>, same: F,
        one: bool, other: bool,
    )
        requires
            stored is Some && refused is Some ==> cma_core_store::rules::answers_one_result_for(same, stored->0, refused->0),
            refused_checkpoint_kept_rule(stored, refused, same, one),
            refused_checkpoint_kept_rule(stored, refused, same, other),
        ensures
            one == other,
    {
    }
}
