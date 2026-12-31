verus! {

pub open spec fn message_recheck_rule(now: Option<u64>, admitted: Option<u64>, waiting: bool, seconds: Option<u64>) -> bool {
    let dated = waiting && now is Some && admitted is Some;
    let age = now->Some_0 - admitted->Some_0;
    match seconds {
        Some(pause) => dated && 0 <= age < 120 && pause == (if age < 30 { 1int } else { 5int }),
        None => !dated || age < 0 || age >= 120,
    }
}

pub open spec fn queue_deadline_rule(now: Option<u64>, deadline: Option<u64>, waiting: bool) -> bool {
    waiting <==> now is Some && deadline is Some && now->Some_0 < deadline->Some_0
}

pub open spec fn recheck_cooldown_rule(interrupt: bool, delay: u128, remaining: u128, retry: u128, cooldown: u128) -> bool {
    if interrupt && delay >= remaining {
        cooldown == vstd::math::min(remaining as int, retry as int)
    } else {
        cooldown == vstd::math::min(delay as int, remaining as int)
    }
}

}
