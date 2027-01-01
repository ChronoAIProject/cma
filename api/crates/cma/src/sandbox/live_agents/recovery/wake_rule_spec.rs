verus! {
pub open spec fn connection_retry_wake_rule(
    waiting: bool,
    observed_at: u64,
    checked_at: u64,
    until: u64,
    armed: Option<u64>,
    wake: ConnectionRetryWake,
) -> bool {
    let held_for_message = waiting && observed_at < until;
    let can_reuse = armed is Some && checked_at < armed->Some_0 && armed->Some_0 <= until;
    &&& (wake is Request) <==> (held_for_message && checked_at >= until)
    &&& (wake is Arm) <==> (held_for_message && checked_at < until && !can_reuse)
    &&& wake is Request ==> wake == ConnectionRetryWake::Request(armed == Some(until))
    &&& wake is Arm ==> wake == ConnectionRetryWake::Arm(until)
}

pub open spec fn elapsed_connection_retry_rule(
    same_timer: bool,
    waiting: bool,
    action: Option<bool>,
) -> bool {
    &&& (action is Some) <==> same_timer
    &&& action is Some ==> action->Some_0 == waiting
}
}
