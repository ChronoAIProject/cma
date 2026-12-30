verus! {

pub open spec fn report_work_state_rule(retained: bool, state: &str) -> bool {
    &&& (retained ==> state@ == "view_running"@)
    &&& (!retained ==> state@ == "running"@)
}

pub open spec fn report_pressure_retry_rule(generation: i64, retry: Option<PressureRetry>) -> bool {
    &&& (retry.is_none() <==> generation != 1)
    &&& (retry matches Some(plan) ==> plan.started_within == 30 && plan.minimum_remaining == 70 && plan.wait_seconds == 5)
}

pub open spec fn report_pressure_created_at_rule(sample: u64, age: u64, created_at: u64) -> bool {
    &&& created_at <= sample
    &&& (created_at == 0 <==> sample <= age)
    &&& (sample > age ==> created_at as int + age as int == sample)
}

pub open spec fn report_work_deadline_rule(sample: u64, delay: u64, deadline: Option<i64>) -> bool {
    let exact = sample as int + delay as int;
    match deadline {
        None => exact > u64::MAX,
        Some(seconds) => exact <= u64::MAX && seconds == (exact as u64) as i64,
    }
}

}
