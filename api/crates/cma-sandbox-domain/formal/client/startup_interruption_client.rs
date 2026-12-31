use cma_sandbox_domain::lease::LeaseObservation;
use cma_sandbox_domain::sandbox::store::memory::agent_lifecycle::startup::interruption::{
    startup_interruption_matches, MemoryStartupInterruption,
};
use vstd::prelude::*;

verus! {

pub fn check_startup_interruption(
    interruption: &MemoryStartupInterruption, fence: u64, seq: u64, lease: LeaseObservation<'_>,
) {
    let ghost lease_id = lease.id;
    let ghost lease_fence = lease.fence;
    let result = startup_interruption_matches(interruption, fence, seq, Some(lease));
    assert(result && lease_fence == interruption.fence ==> lease_id@ == interruption.operation_id@); // checks startup_interruption_rule with startup_interruption_client::check_startup_interruption in store_cases::startup_interruption_keeps_fence_sequence_and_same_fence_identity
    assert(result ==> fence >= interruption.fence && seq >= interruption.cutoff_seq);
}

}
