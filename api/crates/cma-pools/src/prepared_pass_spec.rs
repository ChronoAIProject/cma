verus! {

pub open spec fn prepared_pass_cause_tag(cause: PreparedPassCause, tag: &str) -> bool {
    &&& (cause is Startup) == (tag@ == "startup"@)
    &&& (cause is SafetyTick) == (tag@ == "safety_tick"@)
    &&& (cause is Consumption) == (tag@ == "consumption"@)
    &&& (cause is Reflector) == (tag@ == "reflector"@)
    &&& (cause is Cutover) == (tag@ == "cutover"@)
    &&& (cause is Relay) == (tag@ == "relay"@)
}

pub open spec fn prepared_pass_priority(cause: PreparedPassCause) -> u8 {
    match cause {
        PreparedPassCause::SafetyTick => 0,
        PreparedPassCause::Reflector => 1,
        PreparedPassCause::Relay => 2,
        PreparedPassCause::Startup => 3,
        PreparedPassCause::Cutover => 4,
        PreparedPassCause::Consumption => 5,
    }
}

pub open spec fn prepared_pass_merge(
    prev: Option<PreparedPassCause>,
    next: PreparedPassCause,
    result: PreparedPassCause,
) -> bool {
    match prev {
        None => result == next,
        Some(pending) => {
            result == if prepared_pass_priority(pending) >= prepared_pass_priority(next) {
                pending
            } else {
                next
            }
        },
    }
}

}
