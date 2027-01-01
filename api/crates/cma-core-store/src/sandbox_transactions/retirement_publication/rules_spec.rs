verus! {

pub open spec fn pool_claim_step_rule<R>(observed: PoolClaimObserved<R>, step: PoolClaimStep<R>) -> bool {
    match observed {
        PoolClaimObserved::Next(Some(row)) => step == PoolClaimStep::Check(row),
        PoolClaimObserved::Next(None) => step is Closed,
        PoolClaimObserved::Settled(settled) => step == (if settled { PoolClaimStep::<R>::ReadNext } else { PoolClaimStep::Pending }),
    }
}

}
