verus! {

pub open spec fn covers_batch(member: cma_sandbox_domain::ownership::Member, local: &str, owners: usize) -> bool {
    member.instance_id@ == local@ && owners as int <= member.max_owned_agents as int
}

pub open spec fn batch_capacity_result(
    membership: &Membership, local: &str, owners: usize, result: bool,
) -> bool {
    result <==> exists |index: int| 0 <= index < membership.members@.len()
        && covers_batch(#[trigger] membership.members@[index], local, owners)
}

pub open spec fn batch_observation_result<Leases>(
    observed: BatchReadObservation<Leases>,
    result: BatchReadPlan<Leases>,
) -> bool {
    &&& (result is Reconcile <==>
        (observed matches BatchReadObservation::Read { remaining_ns, .. } && remaining_ns > 0))
    &&& (result matches BatchReadPlan::Reconcile(leases) ==>
        observed matches BatchReadObservation::Read { leases: exact, .. } && exact == leases)
    &&& (result is Refuse <==>
        (observed matches BatchReadObservation::StoreError(error) && !(error is Unavailable)))
    &&& (result matches BatchReadPlan::Refuse(error) ==> observed == BatchReadObservation::StoreError(error))
}

}
