use cma_operation_runner::receiver_renewal::renewal_window_is_live;
use vstd::prelude::*;

verus! {
    pub fn check_renewal_window(old: u128, next: u128, runtime: u128, grant: u128) {
        let accepted = renewal_window_is_live(old, next, runtime, grant);
        assert(accepted == (old != 0 && next != 0 && grant > runtime)); // checks renewal_window_result with check_renewal_window in receiver_renewal::renewal_refuses_expiry_and_inadequate_grant
    }
}
