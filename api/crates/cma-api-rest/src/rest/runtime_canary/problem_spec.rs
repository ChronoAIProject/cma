verus! {

pub open spec fn canary_problem_rule(
    refusal: CanaryRefusal,
    result: (u16, &'static str, &'static str, &'static str),
) -> bool {
    let (status, slug, detail, code) = result;
    &&& ((status == 403) <==> refusal is Forbidden)
    &&& ((status == 422) <==> refusal is Invalid)
    &&& ((status == 409) <==> (refusal is Closed || refusal is Conflict))
    &&& ((status == 503) <==> refusal is Unavailable)
    &&& (refusal is Forbidden ==> slug == "runtime-canary-forbidden"
        && code == "runtime_canary_forbidden"
        && detail == "Runtime canary authority is unavailable to this caller.")
    &&& (refusal is Invalid ==> slug == "runtime-canary-invalid"
        && code == "runtime_canary_invalid"
        && detail == "The runtime canary request is invalid.")
    &&& (refusal is Closed ==> slug == "runtime-canary-closed"
        && code == "runtime_canary_closed"
        && detail == "Fresh runtime canary admission is closed.")
    &&& (refusal is Conflict ==> slug == "runtime-canary-conflict"
        && code == "runtime_canary_conflict"
        && detail == "The request differs from the current runtime canary authority.")
    &&& (refusal is Unavailable ==> slug == "runtime-canary-unavailable"
        && code == "runtime_canary_unavailable"
        && detail == "Runtime canary persistence is unresolved. Retry this request with its original key.")
}

}
