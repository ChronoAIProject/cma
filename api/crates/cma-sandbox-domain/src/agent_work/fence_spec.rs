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


pub open spec fn ordinary_work_owner_rule(
    lease: Option<(&str, u64)>, holder: &str, fence: u64, matches: bool,
) -> bool {
    matches <==> match lease {
        Some((retained_holder, retained_fence)) => retained_holder@ == holder@ && retained_fence == fence,
        None => false,
    }
}

pub open spec fn last_work_fence_rule(next: u64, result: Option<u64>) -> bool {
    match result {
        None => next <= 1,
        Some(fence) => fence > 0 && fence as int + 1 == next as int,
    }
}

}
