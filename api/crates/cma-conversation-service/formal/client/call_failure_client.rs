use cma_conversation_service::call_failure::{
    capacity_chunk, capacity_problem, read_capacity_problem, relay_failure_detail,
    relay_failure_response, CallFailure, CapacityKind, RemoteFailure,
};
use vstd::prelude::*;

verus! {

pub fn check_capacity_problem(code: &str) {
    proof {
        reveal_strlit("relay_capacity_exhausted");
        reveal_strlit("runtime_stream_capacity_exhausted");
        reveal_strlit("runtime_request_capacity_exhausted");
        reveal_strlit("unknown");
    }
    let stream = capacity_problem("runtime_stream_capacity_exhausted");
    assert(stream == RemoteFailure::Runtime(CapacityKind::Stream)); // checks capacity_problem_rule with call_failure_client::check_capacity_problem in call_failure::capacity_failure_boundaries
    let unknown = capacity_problem("unknown");
    assert(unknown is Unavailable);
    let result = capacity_problem(code);
    assert(result is RelayCapacity ==> code@ == "relay_capacity_exhausted"@);
}

pub fn check_read_capacity_problem(status: u16) {
    let capacity = read_capacity_problem(429);
    assert(capacity); // checks read_capacity_problem_rule with call_failure_client::check_read_capacity_problem in call_failure::capacity_failure_boundaries
    let non_capacity = read_capacity_problem(503);
    assert(!non_capacity);
    let observed = read_capacity_problem(status);
    assert(observed == (status == 429));
}

pub fn check_capacity_chunk(held: usize, chunk: usize) {
    let fits = capacity_chunk(4095, 1);
    assert(fits); // checks capacity_chunk_rule with call_failure_client::check_capacity_chunk in call_failure::capacity_failure_boundaries
    let too_large = capacity_chunk(4095, 2);
    assert(!too_large);
    let result = capacity_chunk(held, chunk);
    assert(result && chunk != 0 ==> held as int + chunk as int <= 4096);
}

pub fn check_relay_failure_detail(detail: &str) {
    proof { reveal_strlit("fallback"); }
    let fallback = relay_failure_detail::<u8>(CallFailure::Unavailable, "fallback");
    assert(fallback is Ok && fallback->Ok_0@ == "fallback"@); // checks relay_failure_detail_rule with call_failure_client::check_relay_failure_detail in call_failure::capacity_failure_boundaries
    let runtime = relay_failure_detail(CallFailure::Runtime(7u8), detail);
    assert(runtime == Err(7u8));
    let relay = relay_failure_detail::<u8>(CallFailure::RelayCapacity, detail);
    assert(relay is Ok && relay->Ok_0@ == "relay_capacity_exhausted: slots_exhausted"@);
}

pub fn check_relay_failure_response(capacity: Option<CapacityKind>, reason: u8) {
    let ordinary = relay_failure_response(None, 8u8);
    assert(ordinary == Err(8u8)); // checks relay_failure_response_rule with call_failure_client::check_relay_failure_response in call_failure::capacity_failure_boundaries
    let stream = relay_failure_response(Some(CapacityKind::Stream), 8u8);
    assert(stream == Ok(CapacityKind::Stream));
    let result = relay_failure_response(capacity, reason);
    assert(result is Err ==> capacity is None && result->Err_0 == reason);
}

}
