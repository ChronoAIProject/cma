use cma_auth::rules::browser_admission_wait_fits;
use vstd::prelude::*;

verus! {

pub fn check_browser_admission_wait(waited: u128, allowance: u128) {
    let fits = browser_admission_wait_fits(waited, allowance);
    let first_refused = browser_admission_wait_fits(5_450_000_001, 5_450_000_000);
    let at_limit = browser_admission_wait_fits(5_450_000_000, 5_450_000_000);
    assert((fits ==> (waited as int) - (allowance as int) <= 0) && (!fits ==> waited > allowance) && at_limit && !first_refused); // checks browser_admission_wait_rule with browser_deadline_client::check_browser_admission_wait in browser_admission_credit_is_bounded
}

}
