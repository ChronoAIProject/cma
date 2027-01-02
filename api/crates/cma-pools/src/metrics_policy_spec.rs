verus! {

pub open spec fn observed_ready_replicas_rule(observed: Option<u32>, result: u32) -> bool {
    &&& (observed is None ==> result == 0)
    &&& (observed matches Some(ready) ==> result == ready)
}

pub open spec fn draining_age_ms_rule(
    status: WarmPoolStatus, eligible_at: Option<i64>, now_ms: i64, result: i64,
) -> bool {
    let age = now_ms as int - eligible_at->0 as int;
    &&& result >= 0
    &&& (!(status is Draining) || eligible_at is None || age <= 0 ==> result == 0)
    &&& (status is Draining && eligible_at is Some && 0 < age <= i64::MAX as int
        ==> result as int == age)
    &&& (status is Draining && eligible_at is Some && age > i64::MAX as int
        ==> result == i64::MAX)
}

}
