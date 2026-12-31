use cma_conversation_service::call_failure::{
    capacity_chunk, capacity_problem, read_capacity_problem, relay_failure_detail,
    relay_failure_response, CallFailure, CapacityKind, RemoteFailure,
};

#[test]
fn capacity_failure_boundaries() {
    assert!(read_capacity_problem(429));
    for status in [200, 428, 430, 503] {
        assert!(!read_capacity_problem(status));
    }
    assert!(capacity_chunk(0, 4096));
    assert!(capacity_chunk(4095, 1));
    assert!(!capacity_chunk(4095, 2));
    assert!(!capacity_chunk(usize::MAX, 1));
    assert!(capacity_chunk(4096, 0));
    assert_eq!(
        capacity_problem("relay_capacity_exhausted"),
        RemoteFailure::RelayCapacity
    );
    assert_eq!(
        capacity_problem("runtime_stream_capacity_exhausted"),
        RemoteFailure::Runtime(CapacityKind::Stream)
    );
    assert_eq!(
        capacity_problem("runtime_request_capacity_exhausted"),
        RemoteFailure::Runtime(CapacityKind::Request)
    );
    for malformed in ["", "unknown", "runtime_stream_capacity_exhausted "] {
        assert_eq!(capacity_problem(malformed), RemoteFailure::Unavailable);
    }
    assert_eq!(
        relay_failure_detail::<u8>(CallFailure::Unavailable, "fallback"),
        Ok("fallback")
    );
    assert_eq!(
        relay_failure_detail::<u8>(CallFailure::RelayCapacity, "fallback"),
        Ok("relay_capacity_exhausted: slots_exhausted")
    );
    assert_eq!(
        relay_failure_detail(CallFailure::Runtime(7u8), "fallback"),
        Err(7u8)
    );
    assert_eq!(relay_failure_response(None, 8u8), Err(8u8));
    assert_eq!(
        relay_failure_response(Some(CapacityKind::Stream), 8u8),
        Ok(CapacityKind::Stream)
    );
    assert_eq!(
        relay_failure_response(Some(CapacityKind::Request), 8u8),
        Ok(CapacityKind::Request)
    );
}
