verus! {

pub open spec fn index_build_timeout_rule(seconds: u64, result: Result<i32, &'static str>) -> bool {
    let millis = seconds as int * 1_000;
    if millis <= i32::MAX as int {
        result is Ok && (result->Ok_0) as int == millis
    } else {
        result == Err("Query index timeout is too large")
    }
}

pub open spec fn index_build_reply_rule(
    concern_error: bool,
    before: Option<i64>,
    after: Option<i64>,
    result: Result<bool, &'static str>,
) -> bool {
    if concern_error {
        result == Err("Query index acknowledgement uncertain; inspect and resume")
    } else if before is Some && after is Some {
        let original = (before->0) as int;
        let change = (after->0) as int - original;
        if 0 <= original < i64::MAX as int && 0 <= change <= 1 {
            result == Ok(change == 1)
        } else {
            result == Err("Query index result count inconsistent")
        }
    } else {
        result == Err("index metadata number malformed")
    }
}

} // verus!
