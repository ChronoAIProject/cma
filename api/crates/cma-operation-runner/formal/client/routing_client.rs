use cma_operation_runner::ownership::{
    AcquisitionPlacement as RoutingAgentPlacement, OwnerIdentity as RoutingAgentOwner,
};
use cma_operation_runner::routing::{
    acquired_agent_custody_matches,
    running_agent_custody_matches,
    grant_scope_matches, is_rank_zero, lifecycle_wake_generation, membership_publication, running_placement_holds, select_routing_members,
    renewal_scope_matches, selected_prefix, snapshot_publication, takeover_scope_contains, topology_plan, usable_identity_at, valid_routing_identity,
    work_scope, TopologyPlan,
};
use cma_sandbox_domain::{
    ownership::{Member, PROTOCOL_VERSION},
    placement::bucket_has_shard,
};
use cma_types::{AgentId as RoutingAgentId, SandboxId as RoutingSandboxId};

verus! {

pub fn check_acquired_agent_custody(
    requested: RoutingAgentPlacement<'_>, captured: Option<RoutingAgentPlacement<'_>>,
    owner: RoutingAgentOwner<'_>, scope: &WorkScope<'_>,
) {
    let agent = RoutingAgentId("agent".to_string());
    let sandbox = RoutingSandboxId("sandbox".to_string());
    let expected = RoutingAgentPlacement { agent: &agent, sandbox: &sandbox };
    let fixed_scope = WorkScope { member_instance_id: "member", protocol: 3, buckets: &[], placement_revision: 8 };
    let fixed_owner = RoutingAgentOwner { agent_id: "agent", instance_id: "member", epoch: 5, protocol: 3 };
    let exact = acquired_agent_custody_matches(expected, Some(expected), fixed_owner, &fixed_scope);
    let wrong_holder = acquired_agent_custody_matches(expected, Some(expected),
        RoutingAgentOwner { instance_id: "other", ..fixed_owner }, &fixed_scope);
    let wrong_protocol = acquired_agent_custody_matches(expected, Some(expected),
        RoutingAgentOwner { protocol: 4, ..fixed_owner }, &fixed_scope);
    let accepted = acquired_agent_custody_matches(requested, captured, owner, scope);
    let ghost bound = captured matches Some(target)
        && target.agent.0@ == requested.agent.0@ && target.sandbox.0@ == requested.sandbox.0@
        && owner.agent_id@ == requested.agent.0@ && owner.instance_id@ == scope.member_instance_id@
        && owner.protocol == scope.protocol;
    proof { reveal_strlit("agent"); reveal_strlit("member"); reveal_strlit("other"); }
    assert(exact && !wrong_holder && !wrong_protocol && (accepted <==> bound)); // checks acquired_agent_custody_result with check_acquired_agent_custody in routing_cases::acquired_agent_custody_requires_original_placement_and_scoped_owner
}

pub fn check_running_placement(scope: &WorkScope<'_>, member: &str, recorded: u16, canonical: u16) {
    proof { reveal_strlit("member"); }
    let fixture = WorkScope { member_instance_id: "member", protocol: PROTOCOL_VERSION, buckets: &[2, 3], placement_revision: 8 };
    let wrong_shard = running_placement_holds(&fixture, "member", 2, 3);
    assert(!wrong_shard); // checks running_placement_result with check_running_placement in routing_cases::running_placement_uses_the_canonical_shard_at_the_current_revision
    let placed = running_placement_holds(&fixture, "member", 3, 3);
    assert(placed);
    let accepted = running_placement_holds(scope, member, recorded, canonical);
    assert(accepted ==> member@ == scope.member_instance_id@ && recorded == canonical);
    assert(buckets_sorted(scope.buckets@) ==> accepted == (member@ == scope.member_instance_id@
        && recorded == canonical && bucket_has_shard(scope.buckets@, canonical, 0, scope.buckets@.len() as int)));
}

pub fn check_running_agent_custody(
    scope: &WorkScope<'_>, owner: RoutingAgentOwner<'_>, recorded: u16, canonical: u16,
) {
    let fixed_scope = WorkScope {
        member_instance_id: "member", protocol: 3, buckets: &[3], placement_revision: 8,
    };
    let exact_owner = RoutingAgentOwner {
        agent_id: "agent", instance_id: "member", epoch: 8, protocol: 3,
    };
    let wrong_protocol = RoutingAgentOwner {
        agent_id: "agent", instance_id: "member", epoch: 8, protocol: 4,
    };
    let exact = running_agent_custody_matches(&fixed_scope, exact_owner, 3, 3);
    let wrong = running_agent_custody_matches(&fixed_scope, wrong_protocol, 3, 3);
    let accepted = running_agent_custody_matches(scope, owner, recorded, canonical);
    proof { reveal_strlit("member"); }
    assert(exact && !wrong && (accepted ==> scope.protocol == owner.protocol)); // checks running_agent_custody_result with check_running_agent_custody in routing_cases::running_agent_requires_the_current_owner_protocol_and_bucket
    assert(accepted ==> scope.member_instance_id@ == owner.instance_id@ && recorded == canonical);
    assert(buckets_sorted(scope.buckets@) ==> accepted == (
        scope.member_instance_id@ == owner.instance_id@ && scope.protocol == owner.protocol
        && recorded == canonical && bucket_has_shard(scope.buckets@, canonical, 0, scope.buckets@.len() as int)
    ));
}

pub fn check_takeover_scope(scope: &WorkScope<'_>, shard: u16) {
    proof { reveal_strlit("member"); reveal_strlit(""); }
    let empty = WorkScope { member_instance_id: "", protocol: PROTOCOL_VERSION, buckets: &[2], placement_revision: 3 };
    let anonymous = takeover_scope_contains(&empty, 2);
    assert(!anonymous); // checks takeover_scope_result with check_takeover_scope in routing_cases::takeover_scope_requires_current_protocol_identity_and_bucket
    let valid = WorkScope { member_instance_id: "member", protocol: PROTOCOL_VERSION, buckets: &[2], placement_revision: 3 };
    let includes = takeover_scope_contains(&valid, 2);
    assert(includes);
    let result = takeover_scope_contains(scope, shard);
    assert(result ==> scope.protocol == PROTOCOL_VERSION && scope.member_instance_id@.len() > 0);
    assert(buckets_sorted(scope.buckets@) ==> result == (scope.protocol == PROTOCOL_VERSION
        && scope.member_instance_id@.len() > 0 && bucket_has_shard(scope.buckets@, shard, 0, scope.buckets@.len() as int)));
}

pub fn check_renewal_scope(scope: &WorkScope<'_>, member: &str, revision: u64, shard: u16) {
    proof { reveal_strlit("member"); }
    let current = WorkScope { member_instance_id: "member", protocol: PROTOCOL_VERSION, buckets: &[2], placement_revision: 4 };
    let moved = renewal_scope_matches(&current, "member", 3, 2);
    assert(!moved); // checks renewal_scope_result with check_renewal_scope in routing_cases::renewal_scope_pins_member_and_revision_when_the_bucket_remains
    let same = renewal_scope_matches(&current, "member", 4, 2);
    assert(same);
    let result = renewal_scope_matches(scope, member, revision, shard);
    assert(result ==> scope.member_instance_id@ == member@ && scope.placement_revision == revision
        && scope.protocol == PROTOCOL_VERSION && member@.len() > 0);
    assert(buckets_sorted(scope.buckets@) ==> result == (scope.protocol == PROTOCOL_VERSION
        && scope.member_instance_id@ == member@ && member@.len() > 0 && scope.placement_revision == revision
        && bucket_has_shard(scope.buckets@, shard, 0, scope.buckets@.len() as int)));
}

pub fn check_grant_scope(expected: &WorkScope<'_>, current: &WorkScope<'_>, shard: u16) {
    proof { reveal_strlit("member"); }
    let pinned = WorkScope { member_instance_id: "member", protocol: 3, buckets: &[], placement_revision: 4 };
    let foreign_protocol = WorkScope { member_instance_id: "member", protocol: 2, buckets: &[2], placement_revision: 4 };
    let foreign = grant_scope_matches(&pinned, &foreign_protocol, 2);
    assert(!foreign); // checks grant_scope_result with check_grant_scope in routing_cases::grant_scope_uses_observed_buckets_at_the_pinned_placement
    let same = WorkScope { member_instance_id: "member", protocol: 3, buckets: &[2], placement_revision: 4 };
    let restored = grant_scope_matches(&pinned, &same, 2);
    assert(restored);
    let result = grant_scope_matches(expected, current, shard);
    let ghost same_placement = current.member_instance_id@ == expected.member_instance_id@
        && current.protocol == expected.protocol && current.placement_revision == expected.placement_revision;
    assert(result ==> same_placement);
    assert(buckets_sorted(current.buckets@) ==> result == (same_placement
        && bucket_has_shard(current.buckets@, shard, 0, current.buckets@.len() as int)));
}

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

pub fn check_topology_plan(previous: Option<&[Member]>, current: &[Member], before: u64, after: u64, member: Member) {
    let changed = topology_plan(Some(&[]), &[member], 3, 3);
    assert(changed is Refuse); // checks topology_plan_result with check_topology_plan in routing_cases::topology_reuses_exact_order_and_requires_a_generation_change_for_reassignment
    let reuse = topology_plan(Some(&[]), &[], 3, 4);
    assert(reuse == TopologyPlan::Reuse { revised: true });
    let first = topology_plan(None, &[], 3, 3);
    assert(first is Rebuild);
    let observed = topology_plan(previous, current, before, after);
    if let Some(old) = previous {
        let ghost same_ids = old@.len() == current@.len() && forall|i: int| 0 <= i < current@.len()
            ==> (#[trigger] old@[i]).instance_id@ == current@[i].instance_id@;
        assert(same_ids ==> observed == TopologyPlan::Reuse { revised: before != after });
        assert(!same_ids && before == after ==> observed is Refuse);
        assert(!same_ids && before != after ==> observed is Rebuild);
    } else {
        assert(observed is Rebuild);
    }
}

pub fn check_snapshot_publication(assigned: bool, published_sequence: u64, published_generation: u64,
    sequence: u64, generation: u64) {
    let stale = snapshot_publication(true, 5, 3, 4, 3);
    assert(stale is Refuse); // checks snapshot_publication_result with check_snapshot_publication in routing_cases::snapshot_refresh_refuses_regressions_and_keeps_exact_repeats
    let equal = snapshot_publication(true, 5, 3, 5, 3);
    assert(equal is Keep);
    let fresh = snapshot_publication(true, 5, 3, 6, 3);
    assert(fresh is Apply);
    let result = snapshot_publication(assigned, published_sequence, published_generation, sequence, generation);
    assert(!assigned || published_generation != generation ==> result is Refuse);
    assert(assigned && published_generation == generation ==> ((result is Refuse) == (sequence < published_sequence)));
    assert((result is Keep) == (assigned && published_generation == generation && sequence == published_sequence));
    assert((result is Apply) == (assigned && published_generation == generation && sequence > published_sequence));
}

pub fn check_lifecycle_wake(ready: bool, assigned: bool, delivered: Option<u64>, generation: u64) {
    let repeat = lifecycle_wake_generation(true, true, Some(3), 3);
    assert(repeat is None); // checks lifecycle_wake_result with check_lifecycle_wake in routing_cases::lifecycle_wake_retains_only_a_newer_local_generation
    let next = lifecycle_wake_generation(true, true, Some(3), 4);
    assert(next == Some(4u64));
    let result = lifecycle_wake_generation(ready, assigned, delivered, generation);
    assert(match result {
        Some(wake) => ready && assigned && wake == generation && match delivered { Some(seen) => wake > seen, None => true },
        None => !ready || !assigned || match delivered { Some(seen) => seen >= generation, None => false },
    });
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
