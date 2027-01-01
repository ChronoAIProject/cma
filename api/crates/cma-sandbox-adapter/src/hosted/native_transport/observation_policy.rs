#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("observation_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_spec(status => ensures native_observed_status_rule(raw, status)))]
pub fn observed_native_status(raw: u16) -> Option<u16> {
    if raw == 0 { None } else { Some(raw) }
}

#[cfg_attr(verus_keep_ghost, verus_spec(mark => ensures native_connection_failed_rule(connection, time_out, mark)))]
pub fn native_connection_failed(connection: bool, time_out: bool) -> bool {
    connection || time_out
}

#[cfg_attr(verus_keep_ghost, verus_spec(queued => ensures native_wait_observed_rule(previous, pending, queued)))]
pub fn native_wait_observed(previous: bool, pending: bool) -> bool {
    previous || pending
}
