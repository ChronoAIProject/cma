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

pub open spec fn shard_revision_advance_result(previous: u64, revised: bool, result: Option<u64>) -> bool {
    let ordinal = previous as int + if revised { 1int } else { 0int };
    &&& (result is None <==> ordinal > u64::MAX as int)
    &&& (result matches Some(current) ==> current as int == ordinal)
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

pub open spec fn shard_member_offset_result(sample_ms: i64, expiry_ms: i64, offset: u64) -> bool {
    let elapsed = expiry_ms as int - sample_ms as int;
    let signed = if offset <= i64::MAX as u64 { offset as int }
        else { offset as int - (u64::MAX as int + 1) };
    &&& signed >= i64::MIN as int && signed <= i64::MAX as int
    &&& (elapsed <= i64::MIN as int ==> signed == i64::MIN as int)
    &&& (i64::MIN as int <= elapsed && elapsed <= i64::MAX as int ==> signed == elapsed)
    &&& (elapsed >= i64::MAX as int ==> signed == i64::MAX as int)
}

pub open spec fn shard_lane_plan_result(
    revised: bool, assigned: usize, previous: u64, current: u64, plan: ShardLanePlan,
) -> bool {
    &&& (plan is Quiet <==> !revised || assigned == 0)
    &&& (plan is Wake <==> revised && assigned > 0 && current as int > previous as int + 1)
}

pub open spec fn shard_gained_bucket_result(previous: Seq<u16>, current: Seq<u16>, gained: bool) -> bool {
    !gained <==> forall |index: int| 0 <= index < current.len() ==> previous.contains(#[trigger] current[index])
}

pub open spec fn shard_jump_step_result(key: u64, previous: u64, step: (u64, u64)) -> bool {
    let modulus = 18_446_744_073_709_551_616int;
    let issued_key = (2_862_933_555_777_941_757int * key as int + 1) % modulus;
    let width = 1 + issued_key / 8_589_934_592int;
    let budget = (2_147_483_648int * (1 + previous as int)) % modulus;
    &&& step.0 as int == issued_key
    &&& step.1 as int == budget / width
}

pub open spec fn shard_bucket_owner_result(
    assignments: Option<&[usize]>, members: Seq<Member>, bucket: u16, owner: Option<&Member>,
) -> bool {
    let addressable = match assignments {
        Some(table) => (bucket as int) < table@.len() && table@[bucket as int] < members.len(),
        None => false,
    };
    &&& (owner is Some <==> addressable)
    &&& (owner matches Some(member) ==> {
        let table = assignments->Some_0;
        *member == members[table@[bucket as int] as int]
    })
}

pub open spec fn shard_member_rank_result(
    local: &str, members: Seq<Member>, rank: Option<usize>,
) -> bool {
    &&& (rank is None <==> forall |i: int| 0 <= i < members.len() ==>
        (#[trigger] members[i]).instance_id@ != local@)
    &&& (rank matches Some(index) ==> index < members.len() && members[index as int].instance_id@ == local@
        && forall |i: int| 0 <= i < index ==> (#[trigger] members[i]).instance_id@ != local@)
}

pub open spec fn local_lanes_wake_result(
    revised: bool, requested: bool, serving: bool, holds: bool,
) -> bool {
    holds <==> revised && requested && serving
}

pub open spec fn lifecycle_scope_result(
    member_generation: u64, view_generation: u64, member_span_ns: i128, view_span_ns: i128, holds: bool,
) -> bool {
    holds <==> member_generation == view_generation && member_span_ns > 0 && view_span_ns > 0
}

}
