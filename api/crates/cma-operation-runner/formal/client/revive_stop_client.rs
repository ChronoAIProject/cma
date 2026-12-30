mod revive_stop_cases {
use vstd::prelude::*;
use cma_operation_runner::fenced_timeout::OperationContext;

use cma_operation_runner::fenced_timeout::revive::{
    confirmed_revive_context, confirmed_revive_target, ConfirmedReviveStop,
};

verus! {

pub fn check_confirmed_revive_target<T>(
    receipt: &ConfirmedReviveStop<T>,
    earlier: &OperationContext,
    other_epoch: &OperationContext,
)
    requires earlier == confirmed_revive_context(receipt),
        earlier.owner_epoch == 4, other_epoch.owner_epoch == 3,
{
    let matching = receipt.target_for(earlier);
    assert(matching == Some(confirmed_revive_target(receipt))); // checks confirmed_revive_target_result with revive_stop_cases::check_confirmed_revive_target in fenced_timeout::retained_revive::confirmed_revive_stop_borrows_the_exact_target_under_its_port_custody
    let refused = receipt.target_for(other_epoch);
    assert(refused is None);
}

}

}
