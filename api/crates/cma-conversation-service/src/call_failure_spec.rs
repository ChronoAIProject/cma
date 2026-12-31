verus! {

pub open spec fn capacity_problem_rule(code: &str, result: RemoteFailure) -> bool {
    let relay = code@ == "relay_capacity_exhausted"@;
    let stream = code@ == "runtime_stream_capacity_exhausted"@;
    let request = code@ == "runtime_request_capacity_exhausted"@;
    match result {
        RemoteFailure::Unavailable => !relay && !stream && !request,
        RemoteFailure::RelayCapacity => relay,
        RemoteFailure::Runtime(kind) => (stream && kind is Stream) || (request && kind is Request),
    }
}

pub open spec fn read_capacity_problem_rule(status: u16, result: bool) -> bool {
    result <==> status == 429
}

pub open spec fn capacity_chunk_rule(held: usize, chunk: usize, result: bool) -> bool {
    result <==> chunk == 0 || held as int + chunk as int <= 4096
}

pub open spec fn relay_failure_detail_rule<E>(failure: CallFailure<E>, detail: &str, result: Result<&str, E>) -> bool {
    match failure {
        CallFailure::Unavailable => result is Ok && result->Ok_0@ == detail@,
        CallFailure::RelayCapacity => result is Ok && result->Ok_0@ == "relay_capacity_exhausted: slots_exhausted"@,
        CallFailure::Runtime(error) => result == Err(error),
    }
}

pub open spec fn relay_failure_response_rule<R>(capacity: Option<CapacityKind>, reason: R, result: Result<CapacityKind, R>) -> bool {
    match result {
        Ok(kind) => capacity == Some(kind),
        Err(refusal) => capacity is None && refusal == reason,
    }
}

}
