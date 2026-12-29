use layer2_core::sandbox::agent_io::worker_renew_plan::*;
use vstd::prelude::*;

verus! {

pub fn cutoff_before_nominal_renewal() {
    let result = scheduled_renewal(9_999_999_999, 10_000_000_000);
    assert(result is ConfirmedSafetyDeadline); // checks scheduled_renewal_rule with cutoff_before_nominal_renewal in command_lease::renewal_uses_the_earlier_deadline
}

pub fn a_late_reply_cannot_restore_a_claim() {
    let result = completed_renewal(0, 30_000_000_000);
    assert(result is Expired); // checks completed_renewal_rule with a_late_reply_cannot_restore_a_claim in command_lease::renewal_never_restores_an_expired_window
}

} // verus!
