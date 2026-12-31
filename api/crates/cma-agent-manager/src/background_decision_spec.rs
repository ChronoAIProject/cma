verus! {

pub open spec fn shared_enter_rule(
    capacity: usize, reserved: usize, foreground: usize, available: usize, allowed: bool,
) -> bool {
    allowed == (foreground == 0 || available as int + reserved as int >= capacity as int)
}

pub open spec fn idle_wake_rule(
    active: bool, failures: u32, pending: bool, remaining_ns: u128, plan: Option<bool>,
) -> bool {
    let idle = !active && failures == 0 && !pending;
    match plan {
        Some(shorten) => idle && shorten == (remaining_ns > 0),
        None => !idle,
    }
}

pub open spec fn attempt_start_rule(active: bool, ready: bool, allowed: bool) -> bool {
    allowed == (!active && ready)
}

pub open spec fn attempt_reason_rule(timed_out: bool, complete: Option<bool>, reason: &str) -> bool {
    (reason@ == "deadline"@ && timed_out)
        || (reason@ == "unavailable"@ && !timed_out && complete.is_none())
        || (reason@ == "complete"@ && !timed_out && complete == Some(true))
        || (reason@ == "yielded"@ && !timed_out && complete == Some(false))
}

pub open spec fn attempt_finish_rule(
    reason: &str, failures: u32, interval_ms: u64, plan: (u32, bool, u64),
) -> bool {
    let (next, completed, wait) = plan;
    let complete = reason@ == "complete"@;
    let yielded = reason@ == "yielded"@;
    let failed = !complete && !yielded;
    completed == complete
        && next <= 6
        && (!failed ==> next == 0)
        && (failed ==> (next == 6 && failures >= 5
            || next < 6 && next as int == failures as int + 1))
        && (complete ==> wait == interval_ms)
        && (yielded ==> wait == 250)
        && (failed && next == 6 ==> wait == 60_000)
        && (failed && next < 6 ==> wait as int == 1000 * (1_u64 << next) as int)
}

pub open spec fn jitter_rule(millis: u64, random: u64, delay: u64) -> bool {
    let lower = millis as int - millis as int / 4;
    let width = millis as int - lower + 1;
    lower <= delay <= millis && (delay as int - lower) == random as int % width
}

pub open spec fn background_capacity_rule(capacity: usize, allowed: bool) -> bool {
    allowed == (1 <= capacity)
}

pub open spec fn acquire_foreground_rule(current: usize, next: Option<usize>) -> bool {
    match next {
        None => current == usize::MAX,
        Some(value) => value as int == current as int + 1,
    }
}

pub open spec fn release_foreground_rule(current: usize, next: Option<usize>) -> bool {
    match next {
        None => current == 0,
        Some(value) => value as int + 1 == current as int,
    }
}

}
