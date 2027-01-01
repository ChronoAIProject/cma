use cma_sandbox_adapter::native_http_observation_policy::*;
use vstd::prelude::*;

verus! {

pub fn checks_status_sentinel() {
    let absent = observed_native_status(0);
    let recorded = observed_native_status(503);
    assert(absent is None && recorded == Some(503)); // checks native_observed_status_rule with native_http_observation_checks::checks_status_sentinel in native_http_observation::observation_stays_with_the_active_request
}

pub fn checks_both_failure_flags() {
    let clear = native_connection_failed(false, false);
    let connection = native_connection_failed(true, false);
    let timeout = native_connection_failed(false, true);
    assert(!clear && connection && timeout); // checks native_connection_failed_rule with native_http_observation_checks::checks_both_failure_flags in native_http_observation::observation_stays_with_the_active_request
}

pub fn checks_wait_stays_set() {
    let immediate = native_wait_observed(false, false);
    let first_wait = native_wait_observed(false, true);
    let after_ready = native_wait_observed(first_wait, false);
    assert(!immediate && first_wait && after_ready); // checks native_wait_observed_rule with native_http_observation_checks::checks_wait_stays_set in native_http_observation::wait_observation_is_sticky
}

}
