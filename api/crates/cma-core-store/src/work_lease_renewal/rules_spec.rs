verus! {

pub open spec fn renewal_millis_rule(seconds: Option<u64>, result: Option<i64>) -> bool {
    &&& result is Some <==> (seconds matches Some(value) && value as int * 1_000 <= i64::MAX)
    &&& result matches Some(millis) ==> (seconds matches Some(value) && millis as int == value as int * 1_000)
}

pub open spec fn renewal_deadline_rule(short: bool, result: RenewalDeadline) -> bool {
    result is Short <==> short
}

pub open spec fn legacy_remaining_rule(remaining: i64, result: u64) -> bool {
    &&& result as int >= remaining
    &&& result as int == remaining || result == 0
}

}
