verus! {

pub open spec fn runtime_canary_write_refusal_rule(
    failure: RuntimeCanaryWriteFailure, result: RuntimeCanaryRefusal,
) -> bool {
    match result {
        RuntimeCanaryRefusal::Closed => failure is Closed,
        RuntimeCanaryRefusal::Conflict => failure is Refused,
        RuntimeCanaryRefusal::Forbidden => failure is OwnerUnavailable,
        RuntimeCanaryRefusal::Unavailable => !(failure is Closed || failure is Refused || failure is OwnerUnavailable),
    }
}

}
