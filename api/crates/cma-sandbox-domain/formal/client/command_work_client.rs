use cma_sandbox_domain::command_work::command_lease_live;
use vstd::prelude::*;

verus! {

pub fn check_command_lease_live() {
    let live = command_lease_live(Some(4), Some(5));
    let equal = command_lease_live(Some(5), Some(5));
    let expired = command_lease_live(Some(6), Some(5));
    let missing = command_lease_live(None, Some(5));
    assert(live && !equal && !expired && !missing); // checks command_lease_live_rule with command_work_client::check_command_lease_live in command_work_cases::command_lease_expires_at_the_exact_stored_second
}

} // verus!
