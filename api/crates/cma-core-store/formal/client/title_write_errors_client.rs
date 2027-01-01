use cma_core_store::agent_titles::write_errors::rules::title_reconciliation_error;
use vstd::prelude::*;

verus! {

fn check_title_reconciliation_error() {
    let kept = title_reconciliation_error::<u8, u8>(Ok(4), 9);
    let hidden = title_reconciliation_error::<u8, u8>(Err(4), 9);
    assert(kept == 4 && hidden == 9); // checks title_reconciliation_error_rule with check_title_reconciliation_error in title_write_errors::a_reconciliation_hides_only_the_driver_error
}

}
