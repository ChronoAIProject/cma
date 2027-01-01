verus! {
pub open spec fn connection_retry_wake_rule(
    waiting: bool,
    now: u64,
    until: u64,
    armed: Option<u64>,
    wake: Option<u64>,
) -> bool {
    &&& (wake is Some) <==> (waiting && until > now
        && (armed is Some ==> until < armed->Some_0))
    &&& wake is Some ==> wake->Some_0 == until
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
