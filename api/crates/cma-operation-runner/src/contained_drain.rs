//! Drain observations shared by the Agent Manager shutdown paths.

use crate::legacy_drain::legacy_drain_confirmation;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("contained_drain_spec.rs");

/// An ownership failure during expiry recovery needs the original expiry observation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supervisor_expiry_sample_result(receipt, allow_expiry, result)))]
pub fn supervisor_expiry_sample(
    receipt: Result<Result<(), ()>, bool>,
    allow_expiry: bool,
) -> bool {
    allow_expiry && matches!(receipt, Ok(Err(())))
}

/// Resolve a retained supervisor after observing its exit.
/// An error receipt carries whether Tokio reported cancellation.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures supervisor_exit_result(receipt, confirmed_expiry, result)))]
pub fn supervisor_exit(
    receipt: Result<Result<(), ()>, bool>,
    confirmed_expiry: bool,
) -> Result<(), &'static str> {
    match receipt {
        Ok(Ok(())) | Err(true) => Ok(()),
        Ok(Err(())) if confirmed_expiry => Ok(()),
        Ok(Err(())) => Err("Agent Manager supervisor reported an ownership failure"),
        Err(false) => Err("Agent Manager supervisor terminated unexpectedly"),
    }
}

/// The contained path reports supervisor, custody, then receiver failure in that order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures contained_drain_confirmation_result(supervisor, custody, handoffs@, result)))]
pub fn contained_drain_confirmation<'a, Receiver, ReceiverError, CustodyError>(
    supervisor: &'a Result<(), String>,
    custody: &Result<(), CustodyError>,
    handoffs: &[Result<Receiver, ReceiverError>],
) -> Result<(), &'a str> {
    if let Err(reason) = supervisor {
        return Err(reason.as_str());
    }
    if custody.is_err() {
        return Err("Agent Manager lease operation drain was not confirmed");
    }
    legacy_drain_confirmation(handoffs, &Ok::<(), ()>(()))
}
