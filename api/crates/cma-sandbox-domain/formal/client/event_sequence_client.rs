use cma_sandbox_domain::store::{next_event_sequence, sandbox_event_sequence, SandboxStoreError};
use vstd::prelude::*;

verus! {

pub fn check_event_sequence(count: u64) {
    let first = next_event_sequence(0);
    assert(first == Ok(1)); // checks event_sequence_rule with event_sequence_client::check_event_sequence in store_cases::event_history_keeps_order_and_checks_sequence_bounds
    let last = next_event_sequence(u64::MAX - 1);
    assert(last == Ok(u64::MAX));
    let overflow = next_event_sequence(u64::MAX);
    assert(overflow == Err(SandboxStoreError::SequenceConflict));
    let result = next_event_sequence(count);
    assert(result.is_ok() <==> count < u64::MAX);
}


pub fn check_sandbox_event_append(parent_exists: bool, count: Option<u64>) {
    let absent = sandbox_event_sequence(false, Some(u64::MAX));
    let overflow = sandbox_event_sequence(true, Some(u64::MAX));
    assert(absent == Err(SandboxStoreError::NotFound) && overflow == Err(SandboxStoreError::SequenceConflict)); // checks sandbox_event_append_rule with event_sequence_client::check_sandbox_event_append in store_cases::event_history_keeps_order_and_checks_sequence_bounds
    let unrepresentable = sandbox_event_sequence(true, None);
    let initial = sandbox_event_sequence(true, Some(0));
    assert(unrepresentable == Err(SandboxStoreError::SequenceConflict) && initial == Ok(1));
    let result = sandbox_event_sequence(parent_exists, count);
    assert(result == Err(SandboxStoreError::NotFound) <==> !parent_exists);
    assert(result is Ok <==> parent_exists && count is Some && count->0 < u64::MAX);
    assert(result is Ok ==> result->Ok_0 as int == count->0 as int + 1);
}

}
