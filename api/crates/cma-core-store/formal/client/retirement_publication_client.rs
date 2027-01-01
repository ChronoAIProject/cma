use cma_core_store::sandbox_transactions::retirement_publication::rules::*;
use vstd::prelude::*;

verus! {
    pub fn a_pool_claim_is_checked_before_the_next_is_read(claim: u8) {
        let found = pool_claim_step(PoolClaimObserved::Next(Some(claim)));
        let end = pool_claim_step::<u8>(PoolClaimObserved::Next(None));
        let settled = pool_claim_step::<u8>(PoolClaimObserved::Settled(true));
        let open = pool_claim_step::<u8>(PoolClaimObserved::Settled(false));
        assert(found == PoolClaimStep::Check(claim) && end is Closed && settled is ReadNext && open is Pending); // checks pool_claim_step_rule with retirement_publication_client::a_pool_claim_is_checked_before_the_next_is_read in retirement_publication::a_pool_claim_is_checked_before_the_next_is_read
    }
}
