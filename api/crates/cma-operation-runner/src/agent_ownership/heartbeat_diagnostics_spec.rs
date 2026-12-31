verus! {

pub open spec fn heartbeat_diagnostic_millis_result(millis: u128, result: u64) -> bool {
    (result as u128) == millis % (1u128 << 64)
}

pub open spec fn heartbeat_outcome_result(
    error: Option<&HeartbeatError>, driver_code: Option<i32>, result: Option<&str>,
) -> bool {
    &&& (result is None <==> error is None)
    &&& (result is Some ==> {
        let error = *error->Some_0;
        let label = result->Some_0@;
        ||| error is Deadline && driver_code == Some(50) && label == "server_deadline"@
        ||| error is Deadline && driver_code != Some(50) && label == "deadline"@
        ||| error is Store && {
            let failure = error->Store_0;
            ||| failure is Unavailable && label == "store_unavailable"@
            ||| failure is Stale && label == "stale"@
            ||| failure is IncompatibleProtocol && label == "incompatible"@
            ||| failure is Invalid && label == "invalid"@
        }
    })
}

pub open spec fn heartbeat_cancelled_result(finished: bool, result: Option<&str>) -> bool {
    &&& (result is None <==> finished)
    &&& (result is Some ==> result->Some_0@ == "caller_cancelled"@)
}

}
