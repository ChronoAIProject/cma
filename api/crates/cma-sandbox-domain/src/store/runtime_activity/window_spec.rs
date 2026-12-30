verus! {

pub open spec fn retained_activity_stamp(value: &RuntimeActivityStamp<'_>) -> (i64, i64, u32, u32, Seq<char>) {
    (value.capture_started_at_ms, value.capture_completed_at_ms, value.watermark_seconds,
        value.watermark_increment, value.storage_incarnation@)
}

pub open spec fn retained_activity_stamp_rule(
    left: &RuntimeActivityStamp<'_>, right: &RuntimeActivityStamp<'_>, result: bool,
) -> bool {
    result == (retained_activity_stamp(left) == retained_activity_stamp(right))
}

pub open spec fn capture_lease_rule(expiry: Option<u64>, at_ms: i64, result: Option<bool>) -> bool {
    let expires = expiry->0 as int * 1_000;
    &&& (result is Some <==> expiry is Some && expires <= i64::MAX as int)
    &&& (result is Some ==> result->0 == (expires > at_ms as int))
}

pub open spec fn capture_watermark_seconds_rule(at_ms: i64, result: Option<u32>) -> bool {
    let positive = if at_ms >= 0 { at_ms as int } else { -(at_ms as int) };
    let whole_seconds = if at_ms >= 0 { positive / 1_000 } else { -(positive / 1_000) };
    &&& (result is Some <==> 0 <= whole_seconds <= u32::MAX as int)
    &&& (result is Some ==> result->0 as int == whole_seconds)
}

pub open spec fn capture_interval_rule(start: i64, completed: i64, result: bool) -> bool {
    result == (0 < start && start <= completed && completed as int <= start as int + 5_000)
}

pub open spec fn activity_window_rule(
    first_end: i64, last_start: i64, last_end: i64, uncertainty: u32, at: i64, result: bool,
) -> bool {
    let margin = uncertainty as int;
    let quiet = last_start as int - first_end as int - 2 * margin;
    let age = at as int - last_start as int + margin;
    result == (
        first_end as int + margin <= i64::MAX as int
        && last_start as int - margin >= i64::MIN as int
        && last_end as int + margin <= at as int
        && 900_000 <= quiet <= i64::MAX as int
        && i64::MIN as int <= age <= 30_000
    )
}

}
