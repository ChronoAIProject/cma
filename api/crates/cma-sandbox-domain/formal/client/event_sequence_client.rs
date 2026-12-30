use cma_sandbox_domain::store::{next_event_sequence, SandboxStoreError};
use vstd::prelude::*;

verus! {

pub fn check_event_sequence(count: u64) {
    let first = next_event_sequence(0);
    assert(first == Ok(1)); // checks event_sequence_rule with check_event_sequence in store_cases::event_history_keeps_order_and_checks_sequence_bounds
    let last = next_event_sequence(u64::MAX - 1);
    assert(last == Ok(u64::MAX));
    let overflow = next_event_sequence(u64::MAX);
    assert(overflow == Err(SandboxStoreError::SequenceConflict));
    let result = next_event_sequence(count);
    assert(result.is_ok() <==> count < u64::MAX);
}

}
