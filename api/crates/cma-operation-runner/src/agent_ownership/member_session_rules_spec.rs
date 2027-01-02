verus! {

pub open spec fn open_refusal_result(wait: OpenWait, driver: Option<String>, refusal: OpenRefusal) -> bool {
    &&& (refusal matches OpenRefusal::Driver(reason) ==> driver == Some(reason))
    &&& (refusal is Driver <==> driver is Some)
    &&& (refusal is Conflict <==> driver is None && wait is Conflict)
    &&& (refusal is TimedOut <==> driver is None && wait is Unavailable)
}

pub open spec fn member_update_retry_result(code: Option<i32>, retries: bool) -> bool {
    retries <==> code == Some(112i32)
}

pub open spec fn session_admitted_result(permits: usize, admitted: bool) -> bool {
    admitted <==> permits > 0
}


pub open spec fn missing_member_permit_result(needed: bool, admitted: bool, result: bool) -> bool {
    result <==> needed && !admitted
}

}
