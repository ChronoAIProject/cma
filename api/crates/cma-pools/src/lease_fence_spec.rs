verus! {

pub open spec fn pool_lease_write_step_rule(
    matched: u64,
    predecessor: PoolLeasePredecessor,
    readback: Option<PoolLeaseFenceReadback>,
    result: PoolLeaseWriteStep,
) -> bool {
    let stale = readback matches Some(observed) && observed is StaleFence;
    let held = predecessor is Held;
    &&& (result is Applied <==> matched == 1)
    &&& (result is ReadHeldFence <==> matched != 1 && held && readback is None)
    &&& (result matches PoolLeaseWriteStep::ReadHeldFence(actual) ==>
        predecessor matches PoolLeasePredecessor::Held(expected) && actual == expected)
    &&& (result is StaleFence <==> matched != 1 && held && stale)
    &&& (result is Superseded <==> matched != 1 && (!held || readback is Some && !stale))
}

pub open spec fn pool_lease_successor_rule(
    durable: u64,
    incumbent: Option<u64>,
    result: Option<u64>,
) -> bool {
    let held = incumbent.unwrap_or(0) as int;
    let highest = if held > (durable as int) { held } else { durable as int };
    &&& result is None <==> highest == u64::MAX as int
    &&& result matches Some(next) ==> next as int == highest + 1
}


pub open spec fn pool_lease_cas_rule(
    durable: u64,
    incumbent: Option<u64>,
    revision: u64,
    bump: bool,
    result: PoolLeaseCasPlan,
) -> bool {
    &&& (result.predecessor is Held) <==> (incumbent is Some)
    &&& result.predecessor matches PoolLeasePredecessor::Held(fence)
        ==> incumbent == Some(fence)
    &&& (result.predecessor is Unfenced) <==> (incumbent is None && durable == 0)
    &&& result.predecessor matches PoolLeasePredecessor::Durable(fence) ==> fence == durable
    &&& (result.revision is Keep) <==> !bump
    &&& (result.revision is Overflow) <==> (bump && revision >= i64::MAX as u64)
    &&& result.revision matches PoolLeaseRevision::Set(next) ==> next as int == revision as int + 1
}

}
