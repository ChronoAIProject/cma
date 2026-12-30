use cma_trigger::launch_store_transaction_rules::{settle_launch_reconciliation, LaunchReconciliationError};
use vstd::prelude::*;

verus! {

pub fn check_launch_reconciliation(receipt: u64, refusal: u8) {
    let waited = settle_launch_reconciliation::<u64, u8, u16>(Err(30), 900);
    assert(waited == Err(LaunchReconciliationError::Wait { reason: 30, ambiguous: 900 })); // checks launch_reconciliation_result with check_launch_reconciliation in ambiguous_launch_reconciliation_preserves_readback_and_wait_failure
    let observed = settle_launch_reconciliation::<u64, u8, u16>(Ok(Ok(receipt)), 900);
    assert(observed == Ok(receipt));
    let refused = settle_launch_reconciliation::<u64, u8, u16>(Ok(Err(refusal)), 900);
    assert(refused == Err(LaunchReconciliationError::Readback(refusal)));
}
}
