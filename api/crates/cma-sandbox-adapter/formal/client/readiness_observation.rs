use cma_sandbox_adapter::readiness_observation::{pending_after_read, readiness_timeout};
use vstd::prelude::*;

verus! {

pub fn check_readiness_pending() {
    let pending = pending_after_read(&Result::<Option<u8>, u8>::Ok(None));
    let ready = pending_after_read(&Result::<Option<u8>, u8>::Ok(Some(0)));
    let failed = pending_after_read(&Result::<Option<u8>, u8>::Err(0));
    assert(pending && !ready && !failed); // checks readiness_pending_rule with readiness_observation::check_readiness_pending in readiness_timeout_uses_only_the_latest_validated_pending_observation
}

pub fn check_readiness_timeout(observed: bool, pending: u8, timed_out: u8) {
    let reason = readiness_timeout(observed, pending, timed_out);
    let retained = readiness_timeout(true, 4u8, 8u8);
    let reset = readiness_timeout(false, 4u8, 8u8);
    assert(retained == 4 && reset == 8); // checks readiness_timeout_rule with readiness_observation::check_readiness_timeout in readiness_timeout_uses_only_the_latest_validated_pending_observation
    assert(observed ==> reason == pending);
    assert(!observed ==> reason == timed_out);
}

}
