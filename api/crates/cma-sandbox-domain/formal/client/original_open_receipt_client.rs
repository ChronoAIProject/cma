use cma_sandbox_domain::original_open_receipt::{OriginalOpenReceipt, stored_startup_evidence};
use vstd::prelude::*;

verus! {

pub fn check_original_open_startup(receipt: &OriginalOpenReceipt) {
    let observed = receipt.startup_evidence();
    assert((observed is None) == (stored_startup_evidence(receipt) is None));
    if let Some((operation, fence, conversation)) = observed {
        let ghost stored = stored_startup_evidence(receipt)->Some_0;
        assert(operation@ == stored.0 && fence == stored.1 && conversation@ == stored.2); // checks original_open_startup_rule with original_open_receipt_client::check_original_open_startup in original_open_receipt::original_open_keeps_the_startup_fence_and_conversation
    }
}

} // verus!
