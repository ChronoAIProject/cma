verus! {

pub open spec fn hydrated_fence_rule(recorded: u64, observed: u64, result: u64) -> bool {
    recorded <= result && observed <= result && (result == recorded || result == observed)
}

pub open spec fn work_control_fence_rule(
    operation: u64, next_work: u64, successor: u64, result: Option<u64>,
) -> bool {
    let limit = i64::MAX as u64;
    let usable = next_work > 0 && next_work < limit && successor < limit
        && operation as int + 1 < limit as int;
    match result {
        None => !usable,
        Some(fence) => usable
            && operation < fence && next_work <= fence && successor <= fence
            && (fence as int == operation as int + 1 || fence == next_work || fence == successor),
    }
}

pub open spec fn agent_work_settled_fields<SkillLease, OpLease>(
    ready: Seq<char>, attempts: u32, lease: &Option<SkillLease>,
    cleanup: &Option<String>, op_lease: &Option<OpLease>, at: Seq<char>,
) -> bool {
    ready == at && attempts == 0 && lease is None && cleanup is None && op_lease is None
}

}
