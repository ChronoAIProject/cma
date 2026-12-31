use cma_sandbox_adapter::hosted_handshake_errors::{
    protected_setup_error, SetupError, SetupErrorDisposition,
};
use vstd::prelude::*;

verus! {

fn check_protected_setup_error(error: SetupError) {
    let disposition = protected_setup_error(error);
    assert(disposition is Preserve ==> error is AccessRevoked || error is StaleFence
        || error is NativeClaimNotReady || error is RuntimeCapacity
        || error is TransactionCleanupCapacityExhausted);
    let fence = protected_setup_error(SetupError::StaleFence);
    assert(fence is Preserve); // checks protected_setup_error_rule with check_protected_setup_error in protected_setup::all_protected_error_variants_keep_their_original_disposition
    let invalid = protected_setup_error(SetupError::RuntimeTargetStartupExited);
    assert(invalid is Rejected);
    let held = protected_setup_error(SetupError::RuntimeLedgerHold);
    assert(held is RuntimeLedgerHold);
}

}
