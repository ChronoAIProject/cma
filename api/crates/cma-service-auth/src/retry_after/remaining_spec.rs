verus! {

pub open spec fn retry_duration_rule(delay: u128, elapsed: u128, result: (u64, u32)) -> bool {
    let difference = if elapsed < delay { delay as int - elapsed as int } else { 0 };
    &&& (result.1 as u128) < NANOS_PER_SECOND
    &&& result.0 as int * NANOS_PER_SECOND as int + result.1 as int == difference
}

}
