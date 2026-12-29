use cma_operation_runner::routing::{
    is_rank_zero, membership_publication, select_routing_members, selected_prefix, usable_identity_at,
    valid_routing_identity, work_scope,
};
use cma_sandbox_domain::ownership::Member;

verus! {

pub fn check_membership_publication(draining: bool, prior: Option<(u64, u64)>, sequence: u64, generation: u64) {
    let drained = membership_publication(true, Some((7, 3)), 7, 3);
    assert(drained is Refuse); // checks membership_publication_result with check_membership_publication in routing_cases::publication_drains_before_repeat_and_rejects_a_regression
    let same = membership_publication(false, Some((7, 3)), 7, 3);
    assert(same is Keep);
    let next = membership_publication(false, Some((7, 3)), 8, 3);
    assert(next is Apply);
    let result = membership_publication(draining, prior, sequence, generation);
    assert(draining ==> result is Refuse);
    assert((result is Keep) == (!draining && prior == Some((sequence, generation))));
    assert((result is Apply) == (!draining && match prior {
        Some((old_sequence, old_generation)) => old_sequence < sequence && old_generation <= generation,
        None => true,
    }));
}

pub fn check_routing_identity(ordered: &[&Member], index: usize, id: String)
    requires id@ == "a"@,
{
    proof { reveal_strlit("a"); }
    let member = Member {
        instance_id: id, protocol: 1, relay_address: String::new(), expires_at_ms: 21,
        draining: false, owned_agents: 3, max_owned_agents: 3,
    };
    let duplicate = valid_routing_identity(&[&member, &member], 1);
    assert(!duplicate); // checks routing_identity_result with check_routing_identity in routing_cases::routing_identity_requires_a_nonempty_value_distinct_from_the_predecessor
    let first = valid_routing_identity(&[&member], 0);
    assert(first);
    let result = valid_routing_identity(ordered, index);
    assert(result == (index < ordered@.len() && ordered@[index as int].instance_id@.len() > 0
        && (index == 0 || ordered@[index - 1].instance_id@ != ordered@[index as int].instance_id@)));
}

proof fn selection_preserves_prefix(ordered: Seq<&Member>, now_ms: i64, first: nat, end: nat)
    requires first <= end <= ordered.len(),
    ensures
        selected_prefix(ordered, now_ms, first).len() <= selected_prefix(ordered, now_ms, end).len(),
        forall|i: int| 0 <= i < selected_prefix(ordered, now_ms, first).len()
            ==> #[trigger] selected_prefix(ordered, now_ms, end)[i] == selected_prefix(ordered, now_ms, first)[i],
    decreases end,
{
    if first < end {
        selection_preserves_prefix(ordered, now_ms, first, (end - 1) as nat);
        reveal_with_fuel(selected_prefix, 2);
    }
}

proof fn selection_contains_only_eligible_members(ordered: Seq<&Member>, now_ms: i64, end: nat, position: int)
    requires end <= ordered.len(), 0 <= position < selected_prefix(ordered, now_ms, end).len(),
    ensures exists|i: int| 0 <= i < end && (#[trigger] ordered[i]) == selected_prefix(ordered, now_ms, end)[position]
        && ordered[i].expires_at_ms > now_ms && !ordered[i].draining,
    decreases end,
{
    reveal_with_fuel(selected_prefix, 2);
    assert(end > 0);
    let prefix = selected_prefix(ordered, now_ms, (end - 1) as nat);
    if position < prefix.len() {
        selection_contains_only_eligible_members(ordered, now_ms, (end - 1) as nat, position);
    } else {
        assert(ordered[end - 1] == selected_prefix(ordered, now_ms, end)[position]);
    }
}

pub fn check_routing_members(ordered: &[&Member], index: usize, now_ms: i64, id: String, empty: String)
    requires id@ == "member-a"@, empty@.len() == 0,
{
    let denied = Member {
        instance_id: empty, protocol: 1, relay_address: String::new(), expires_at_ms: 21,
        draining: true, owned_agents: 3, max_owned_agents: 3,
    };
    let invalid = [&denied];
    let observed: &[&Member] = &invalid;
    let rejected = select_routing_members(observed, 21);
    assert(!usable_identity_at(observed@, 0));
    assert(rejected is None); // checks routing_members_result with check_routing_members in routing_cases::ordered_selection_refuses_invalid_identity_before_dropping_members
    proof { reveal_strlit("member-a"); }
    let admitted = Member { draining: false, instance_id: id, ..denied };
    let valid = [&admitted];
    let observed: &[&Member] = &valid;
    assert forall|i: int| 0 <= i < observed@.len() implies #[trigger] usable_identity_at(observed@, i) by {
        assert(i == 0);
    }
    proof { reveal_with_fuel(selected_prefix, 2); }
    let selected = select_routing_members(observed, 20);
    assert(selected is Some && selected->Some_0@.len() == 1 && selected->Some_0@[0] == &admitted);
    let expired = select_routing_members(observed, 21);
    assert(expired is Some && expired->Some_0@.len() == 0);

    let result = select_routing_members(ordered, now_ms);
    let ghost valid_identities = forall|i: int| 0 <= i < ordered@.len() ==>
        (#[trigger] ordered@[i]).instance_id@.len() > 0
        && (i == 0 || ordered@[i - 1].instance_id@ != ordered@[i].instance_id@);
    assert(valid_identities ==> result is Some) by {
        if valid_identities {
            assert forall|i: int| 0 <= i < ordered@.len() implies #[trigger] usable_identity_at(ordered@, i) by {
                assert(ordered@[i].instance_id@.len() > 0);
                assert(i == 0 || ordered@[i - 1].instance_id@ != ordered@[i].instance_id@);
            }
        }
    }
    if index < ordered.len() {
        assert(result is Some ==> ordered@[index as int].instance_id@.len() > 0) by {
            if result is Some { assert(usable_identity_at(ordered@, index as int)); }
        }
        assert(result is Some && index > 0 ==> ordered@[index - 1].instance_id@ != ordered@[index as int].instance_id@) by {
            if result is Some { assert(usable_identity_at(ordered@, index as int)); }
        }
    }
}

pub fn check_routing_selection_order(ordered: &[&Member], first: usize, later: usize, output_index: usize, now_ms: i64) {
    let result = select_routing_members(ordered, now_ms);
    if let Some(selected) = result {
        if output_index < selected.len() {
            assert(exists|i: int| 0 <= i < ordered@.len() && (#[trigger] ordered@[i]) == selected@[output_index as int]
                && ordered@[i].expires_at_ms > now_ms && !ordered@[i].draining) by {
                selection_contains_only_eligible_members(ordered@, now_ms, ordered@.len(), output_index as int);
            }
        }
        if first < later && later < ordered.len() {
            proof {
                if ordered@[first as int].expires_at_ms > now_ms && !ordered@[first as int].draining
                    && ordered@[later as int].expires_at_ms > now_ms && !ordered@[later as int].draining {
                    let first_position = selected_prefix(ordered@, now_ms, first as nat).len();
                    let later_position = selected_prefix(ordered@, now_ms, later as nat).len();
                    let first_end = (first + 1) as nat;
                    let later_end = (later + 1) as nat;
                    reveal_with_fuel(selected_prefix, 2);
                    assert(selected_prefix(ordered@, now_ms, first_end).len() == first_position + 1);
                    selection_preserves_prefix(ordered@, now_ms, first_end, later as nat);
                    selection_preserves_prefix(ordered@, now_ms, first_end, ordered@.len());
                    selection_preserves_prefix(ordered@, now_ms, later_end, ordered@.len());
                    assert(first_position < later_position < selected@.len());
                    assert(selected@[first_position as int] == ordered@[first as int]);
                    assert(selected@[later_position as int] == ordered@[later as int]);
                    assert(exists|i: int, j: int| 0 <= i < j < selected@.len()
                        && (#[trigger] selected@[i]) == ordered@[first as int]
                        && (#[trigger] selected@[j]) == ordered@[later as int]);
                }
            }
        }
    }
}

pub fn check_rank_zero(rank: Option<usize>) {
    let absent = is_rank_zero(None);
    assert(!absent); // checks rank_zero_result with check_rank_zero in routing_cases::rank_zero_requires_the_first_local_rank
    let first = is_rank_zero(Some(0));
    assert(first);
    let result = is_rank_zero(rank);
    assert(result == (rank == Some(0usize)));
}

pub fn check_work_scope(members: &[Member], rank: Option<usize>, buckets: &[u16], revision: u64, id: String)
    requires id@ == "member-z"@,
{
    let absent = work_scope(members, None, buckets, revision);
    assert(absent is None); // checks work_scope_result with check_work_scope in routing_cases::work_scope_carries_the_ranked_member_and_exact_placement_fields
    let one = [Member {
        instance_id: id, protocol: 2, relay_address: String::new(), expires_at_ms: 21,
        draining: false, owned_agents: 3, max_owned_agents: 3,
    }];
    let assigned = [5u16, 11u16];
    let present = work_scope(&one, Some(0), &assigned, 9);
    assert(present is Some && present->Some_0.member_instance_id@ == "member-z"@
        && present->Some_0.protocol == 2 && present->Some_0.buckets@ == seq![5u16, 11u16]
        && present->Some_0.placement_revision == 9);
    let result = work_scope(members, rank, buckets, revision);
    match rank {
        Some(index) if index < members.len() => {
            assert(result is Some);
            let ghost scope = result->Some_0;
            assert(scope.member_instance_id@ == members@[index as int].instance_id@);
            assert(scope.protocol == members@[index as int].protocol);
            assert(scope.buckets@ == buckets@ && scope.placement_revision == revision);
        },
        _ => assert(result is None),
    }
}

}
