verus! {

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
