verus! {

pub open spec fn lifecycle_generations_match_result(
    member_generation: u64, view_generation: u64, matched: bool,
) -> bool {
    !matched <==> member_generation != view_generation
}

pub open spec fn lifecycle_scope_windows_result(
    member_span_ns: i128, view_span_ns: i128, live: bool,
) -> bool {
    !live <==> member_span_ns <= 0 || view_span_ns <= 0
}

pub open spec fn lifecycle_lane_wake_result(revised: bool, requested: bool, wake: bool) -> bool {
    !wake <==> !revised || !requested
}


pub open spec fn shard_sample_window_result(start_span_ns: i128, expiry_span_ns: i128, live: bool) -> bool {
    !live <==> start_span_ns > 0 || expiry_span_ns <= 0
}

pub open spec fn shard_revision_notice_result(before: u64, after: u64, result: Option<u64>) -> bool {
    &&& (result is Some <==> before != after)
    &&& (result matches Some(revision) ==> revision == after)
}


pub open spec fn standalone_membership_result(
    standalone: bool, local: &str, members: Seq<&Member>, admitted: bool,
) -> bool {
    !admitted <==> standalone && (members.len() != 1 || members[0].instance_id@ != local@)
}

pub open spec fn shard_member_rank_result(
    local: &str, members: Seq<Member>, rank: Option<usize>,
) -> bool {
    &&& (rank is None <==> forall |i: int| 0 <= i < members.len() ==>
        (#[trigger] members[i]).instance_id@ != local@)
    &&& (rank matches Some(index) ==> index < members.len() && members[index as int].instance_id@ == local@
        && forall |i: int| 0 <= i < index ==> (#[trigger] members[i]).instance_id@ != local@)
}

}
