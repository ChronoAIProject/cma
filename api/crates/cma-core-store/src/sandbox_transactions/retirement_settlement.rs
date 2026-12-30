//! Settlement observations taken under the current retirement transaction.

use std::future::Future;

/// Observations from the transaction that owns the original retirement seal.
pub trait RetirementFinalityPort {
    type Error: Send;

    fn seal_is_settled(&mut self) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    fn pool_claim_is_outstanding(
        &mut self,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send;

    fn archive_is_pending(&self) -> Result<bool, Self::Error>;
}

// formal: blocked — The MongoDB ClientSession is borrowed across async driver reads. retirement_gate decides whether each observed result allows the next read or publication. | retirement_settlement::settlement_checks_follow_the_original_transaction_order
pub async fn retirement_can_publish<P: RetirementFinalityPort>(
    port: &mut P,
) -> Result<bool, P::Error> {
    if !retirement_gate(RetirementGate::SealSettlement(port.seal_is_settled().await))? {
        return Ok(false);
    }
    if !retirement_gate(RetirementGate::PoolClaimOutstanding(
        port.pool_claim_is_outstanding().await,
    ))? {
        return Ok(false);
    }
    retirement_gate(RetirementGate::ArchivePending(port.archive_is_pending()))
}

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum RetirementGate<E> {
    SealSettlement(Result<bool, E>),
    PoolClaimOutstanding(Result<bool, E>),
    ArchivePending(Result<bool, E>),
}

#[cfg(verus_keep_ghost)]
include!("retirement_settlement_spec.rs");

// Rule — Only a settled seal, no pool Claim debt or a clear archive clears its own gate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures retirement_gate_result(observation, result)))]
pub fn retirement_gate<E>(observation: RetirementGate<E>) -> Result<bool, E> {
    match observation {
        RetirementGate::SealSettlement(settlement) => settlement,
        RetirementGate::PoolClaimOutstanding(pending) | RetirementGate::ArchivePending(pending) => {
            match pending {
                Ok(outstanding) => Ok(!outstanding),
                Err(error) => Err(error),
            }
        }
    }
}
