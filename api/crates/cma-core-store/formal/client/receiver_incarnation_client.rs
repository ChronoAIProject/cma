use cma_core_store::sandbox_transactions::receiver_incarnation_rules::expected_receiver_epoch;
use vstd::prelude::*;

verus! {
    pub fn an_unowned_context_expects_no_epoch() {
        let absent = expected_receiver_epoch(0);
        let held = expected_receiver_epoch(5);
        let wide = expected_receiver_epoch(u64::MAX);
        assert(absent matches Ok(None) && held matches Ok(Some(5)) && wide is Err); // checks expected_receiver_epoch_rule with receiver_incarnation_client::an_unowned_context_expects_no_epoch in sandbox_claim_rules::an_unowned_context_expects_no_epoch
    }
}
