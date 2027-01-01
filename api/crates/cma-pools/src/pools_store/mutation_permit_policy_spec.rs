verus! {

pub open spec fn mutation_permit_admission_rule(
    pool_id: &str, operation: &str, owner: &str, lease_fence: u64, now_ms: i64, margin_ms: i64,
    result: Option<MutationPermitAdmission<'_>>,
) -> bool {
    &&& (result is Some) <==> lease_fence <= i64::MAX as u64
    &&& (result matches Some(plan) ==> {
        let cutoff = now_ms as int + margin_ms as int;
        &&& plan.minimum_lease_until_ms as int == if cutoff < i64::MIN as int {
            i64::MIN as int
        } else if cutoff > i64::MAX as int {
            i64::MAX as int
        } else {
            cutoff
        }
        &&& plan.pool_id@ == pool_id@
        &&& plan.operation@ == operation@
        &&& plan.owner@ == owner@
        &&& plan.fence as int == lease_fence as int
        &&& plan.admitting_statuses@[0]@ == "preparing"@
        &&& plan.admitting_statuses@[1]@ == "active"@
        &&& plan.admitting_statuses@[2]@ == "draining"@
    })
}

pub open spec fn pending_mutation_permit_rule(pending: Option<PoolMutationPermit>, result: PermitAdmission) -> bool {
    &&& (result is Refused) <==> (pending is None)
    &&& (result is Pending) <==> (pending is Some)
    &&& (result matches PermitAdmission::Pending(permit) ==> pending == Some(permit))
}

pub open spec fn mutation_permit_replicas_rule(stored: i64, result: Option<u32>) -> bool {
    &&& (result is Some) <==> 0 <= stored as int <= u32::MAX as int
    &&& (result matches Some(replicas) ==> replicas as int == stored as int)
}

}
