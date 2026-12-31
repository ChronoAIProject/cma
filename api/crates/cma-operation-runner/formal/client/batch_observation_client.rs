use cma_sandbox_domain::ownership::{Membership, OwnershipError};
use vstd::prelude::*;
use cma_operation_runner::agent_ownership::batch_observation::{
    batch_observation_plan, member_has_batch_capacity, BatchReadObservation, BatchReadPlan,
};

verus! {

pub fn check_batch_capacity() {
    let mut members = Vec::new();
    members.push(cma_sandbox_domain::ownership::Member {
        instance_id: String::new(), protocol: 1, relay_address: String::new(), expires_at_ms: 20,
        draining: false, owned_agents: 0, max_owned_agents: 1,
    });
    let sample = Membership { now_ms: 0, members };
    let local = sample.members[0].instance_id.as_str();
    let exact = member_has_batch_capacity(&sample, local, 1);
    assert(exact); // checks batch_capacity_result with check_batch_capacity in batch_observation::batch_observation_capacity_uses_exact_member_and_includes_equality
    let too_many = member_has_batch_capacity(&sample, local, 2);
    assert(!too_many);
}

pub fn check_batch_observation(error: OwnershipError)
    requires !(error is Unavailable),
{
    let expired = batch_observation_plan(BatchReadObservation::Read { leases: 41u8, remaining_ns: 0 });
    assert(expired is Contain); // checks batch_observation_result with check_batch_observation in batch_observation::batch_observation_preserves_payload_and_refuses_at_cutoff
    let live = batch_observation_plan(BatchReadObservation::Read { leases: 41u8, remaining_ns: 1 });
    assert(live == BatchReadPlan::Reconcile(41u8));
    let ghost expected = error;
    let failed = batch_observation_plan::<u8>(BatchReadObservation::StoreError(error));
    assert(failed == BatchReadPlan::Refuse(expected));
    let timed_out = batch_observation_plan::<u8>(BatchReadObservation::TimedOut);
    assert(timed_out is Contain);
}

}
