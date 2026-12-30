use cma_documents::rules::mongo_quota::*;
use vstd::prelude::*;

verus! {
pub fn check_grant_retry_delay(attempt: u32, seed: u64) {
    let delay = grant_retry_delay(attempt, seed);
    let first = grant_retry_delay(0, 12);
    let earliest = grant_retry_delay(1, 0);
    let wrapped = grant_retry_delay(1, 0x8000_0000_0000_0000);
    let latest = grant_retry_delay(4, 0xf000_0000_0000_0000);
    let refused = grant_retry_delay(5, 0);
    proof {
        assert(0int / 9_223_372_036_854_775_808int == 0);
        assert(9_223_372_036_854_775_808int / 9_223_372_036_854_775_808int == 1);
        assert(17_293_822_569_102_704_640int / 1_152_921_504_606_846_976int == 15);
    }
    assert((delay is Some) == (1 <= attempt && attempt <= 4) && first is None && earliest == Some(10) && wrapped == Some(11) && latest == Some(95) && refused is None); // checks grant_retry_delay_result with mongo_quota_client::check_grant_retry_delay in mongo_ledger_scope_and_debit
}
}
