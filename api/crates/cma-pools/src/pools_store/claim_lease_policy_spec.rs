verus! {

pub open spec fn pool_claim_lease_matches_rule(
    expected: &PoolClaimLeaseLookup<'_>, observed: &PoolClaimLeaseLookup<'_>, matches: bool,
) -> bool {
    matches <==> {
        &&& observed.identity.claim_key@ == expected.identity.claim_key@
        &&& observed.identity.pool_id@ == expected.identity.pool_id@
        &&& observed.identity.sandbox_id@ == expected.identity.sandbox_id@
        &&& observed.identity.owner_id@ == expected.identity.owner_id@
        &&& observed.identity.claim_name@ == expected.identity.claim_name@
        &&& observed.identity.op_id@ == expected.identity.op_id@
        &&& observed.fence == expected.fence && observed.fence > 0
    }
}

pub open spec fn prepared_pool_claim_lease_rule(
    claim_key: &str, pool_id: &str, sandbox_id: &str, claim_name: &str, op_id: &str,
    fence: u64, result: Option<PoolClaimLeaseLookup<'_>>,
) -> bool {
    &&& (result is Some) <==> fence <= i64::MAX as u64
    &&& (result matches Some(plan) ==> {
        &&& plan.identity.claim_key@ == claim_key@
        &&& plan.identity.pool_id@ == pool_id@
        &&& plan.identity.sandbox_id@ == sandbox_id@
        &&& plan.identity.owner_id@ == "__cma_system_warm_pool__"@
        &&& plan.identity.claim_name@ == claim_name@
        &&& plan.identity.op_id@ == op_id@
        &&& plan.fence as int == fence as int
    })
}

pub open spec fn predecessor_claim_lease_rule(
    guard: PredecessorGuard, identity: PoolClaimLeaseIdentity<'_>, result: PredecessorClaimLeaseLookup<'_>,
) -> bool {
    &&& (result is Exact) <==> guard is Open
    &&& (result is ClaimKey) <==> guard is Settled
    &&& (result is Skip) <==> guard is Ended
    &&& (result matches PredecessorClaimLeaseLookup::Exact(fields) ==> fields.identity == identity && fields.fence == 1)
    &&& (result matches PredecessorClaimLeaseLookup::ClaimKey(key) ==> key == identity.claim_key)
}

}
