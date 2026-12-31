use cma_sandbox_domain::placement::bucket_assignment_result;

verus! {

pub open spec fn takeover_scope_result(scope: &WorkScope<'_>, shard: u16, result: bool) -> bool {
    let identified = scope.protocol == PROTOCOL_VERSION && scope.member_instance_id@.len() > 0;
    (result ==> identified) && (identified ==> bucket_assignment_result(scope.buckets@, shard, result))
}

pub open spec fn renewal_scope_result(scope: &WorkScope<'_>, member: &str, revision: u64, shard: u16, result: bool) -> bool {
    let pinned = (scope.member_instance_id@, scope.placement_revision) == (member@, revision);
    let identified = scope.protocol == PROTOCOL_VERSION && member@.len() > 0;
    (result ==> pinned && identified)
        && (pinned && identified ==> bucket_assignment_result(scope.buckets@, shard, result))
}

pub open spec fn grant_scope_result(expected: &WorkScope<'_>, current: &WorkScope<'_>, shard: u16, result: bool) -> bool {
    let same_placement = (current.member_instance_id@, current.protocol, current.placement_revision)
        == (expected.member_instance_id@, expected.protocol, expected.placement_revision);
    (result ==> same_placement)
        && (same_placement ==> bucket_assignment_result(current.buckets@, shard, result))
}

pub open spec fn acquired_agent_custody_result(
    requested: AcquisitionPlacement<'_>, captured: Option<AcquisitionPlacement<'_>>,
    owner: OwnerIdentity<'_>, scope: &WorkScope<'_>, accepted: bool,
) -> bool {
    let scoped_identity = (requested.agent.0@, scope.member_instance_id@, scope.protocol);
    let received_identity = (owner.agent_id@, owner.instance_id@, owner.protocol);
    accepted <==> (captured matches Some(placement)
        && (placement.agent.0@, placement.sandbox.0@) == (requested.agent.0@, requested.sandbox.0@)
        && received_identity == scoped_identity)
}

pub open spec fn running_placement_result(scope: &WorkScope<'_>, member: &str, recorded: u16,
    canonical: u16, accepted: bool) -> bool {
    let lease_shard = (member@, canonical);
    let assigned_shard = (scope.member_instance_id@, recorded);
    &&& (accepted ==> assigned_shard == lease_shard)
    &&& (assigned_shard == lease_shard ==> bucket_assignment_result(scope.buckets@, recorded, accepted))
}

pub open spec fn running_agent_custody_result(
    scope: &WorkScope<'_>, owner: OwnerIdentity<'_>, recorded: u16, canonical: u16, accepted: bool,
) -> bool {
    let same_assignment = (scope.member_instance_id@, scope.protocol, recorded)
        == (owner.instance_id@, owner.protocol, canonical);
    &&& (accepted ==> same_assignment)
    &&& (same_assignment ==> bucket_assignment_result(scope.buckets@, recorded, accepted))
}

pub open spec fn membership_publication_result(
    draining: bool, prior: Option<(u64, u64)>, sequence: u64, generation: u64, result: Publication,
) -> bool {
    let repeat = !draining && prior == Some((sequence, generation));
    let advances = !draining && match prior {
        Some((seen, topology)) => seen < sequence && topology <= generation,
        None => true,
    };
    (result is Apply <==> advances)
        && (result is Keep <==> repeat)
        && (result is Refuse <==> !(advances || repeat))
}

pub open spec fn same_member_identities_at(previous: Seq<Member>, current: Seq<Member>) -> bool {
    previous.len() == current.len() && forall|i: int| 0 <= i < current.len()
        ==> (#[trigger] previous[i]).instance_id@ == current[i].instance_id@
}

pub open spec fn topology_plan_result(previous: Option<&[Member]>, current: Seq<Member>, before: u64,
    after: u64, result: TopologyPlan) -> bool {
    let same_topology = match previous {
        Some(old) => same_member_identities_at(old@, current),
        None => false,
    };
    let current_generation = before == after;
    (result is Refuse <==> previous is Some && current_generation && !same_topology)
        && (result is Rebuild <==> !same_topology && (!current_generation || previous is None))
        && match result { TopologyPlan::Reuse { revised } => same_topology && revised == !current_generation, _ => true }
}

pub open spec fn snapshot_publication_result(assigned: bool, published_sequence: u64, published_generation: u64,
    sequence: u64, generation: u64, result: Publication) -> bool {
    let view_is_current = assigned && published_generation == generation;
    (result is Apply <==> view_is_current && published_sequence < sequence)
        && (result is Keep <==> view_is_current && published_sequence == sequence)
        && (result is Refuse <==> !(view_is_current && published_sequence <= sequence))
}

pub open spec fn lifecycle_wake_result(ready: bool, assigned: bool, delivered: Option<u64>,
    generation: u64, result: Option<u64>) -> bool {
    let has_pending_generation = delivered is None || delivered->Some_0 < generation;
    (result is Some <==> ready && assigned && has_pending_generation)
        && (result is Some ==> result->Some_0 == generation)
}

pub open spec fn usable_identity_at(ordered: Seq<&Member>, index: int) -> bool {
    &&& 0 <= index < ordered.len()
    &&& ordered[index].instance_id@.len() != 0
    &&& (index == 0 || ordered[index - 1].instance_id@ != ordered[index].instance_id@)
}

pub open spec fn routing_identity_result(ordered: Seq<&Member>, index: usize, result: bool) -> bool {
    result == usable_identity_at(ordered, index as int)
}

pub open spec fn selected_prefix<'a>(ordered: Seq<&'a Member>, now_ms: i64, count: nat) -> Seq<&'a Member>
    decreases count,
{
    if count == 0 {
        Seq::empty()
    } else {
        let prior = selected_prefix(ordered, now_ms, (count - 1) as nat);
        let last = ordered[count - 1];
        if now_ms < last.expires_at_ms && !last.draining { prior.push(last) } else { prior }
    }
}

pub open spec fn routing_members_result<'a>(ordered: Seq<&'a Member>, now_ms: i64, result: Option<Vec<&'a Member>>) -> bool {
    if forall|i: int| 0 <= i < ordered.len() ==> #[trigger] usable_identity_at(ordered, i) {
        result is Some && result->Some_0@ == selected_prefix(ordered, now_ms, ordered.len())
    } else {
        result is None
    }
}

pub open spec fn rank_zero_result(local_rank: Option<usize>, result: bool) -> bool {
    result <==> local_rank == Some(0usize)
}

pub open spec fn work_scope_result(
    members: Seq<Member>, local_rank: Option<usize>, buckets: Seq<u16>, revision: u64,
    result: Option<WorkScope<'_>>,
) -> bool {
    match local_rank {
        Some(rank) if rank < members.len() =>
            result is Some && {
                let scope = result->Some_0;
                let member = members[rank as int];
                scope.member_instance_id@ == member.instance_id@ && scope.protocol == member.protocol
                    && scope.buckets@ == buckets && scope.placement_revision == revision
            },
        _ => result is None,
    }
}

}
