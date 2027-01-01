#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("update_capture_policy_spec.rs");

/// Keep the first forwarded domain update and return any excess update to its owner.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures hosted_capture_offer_rule(*old(captured), update, *final(captured), result)
))]
pub fn hosted_capture_offer<T>(captured: &mut Option<T>, update: T) -> Result<(), T> {
    if captured.is_some() {
        Err(update)
    } else {
        *captured = Some(update);
        Ok(())
    }
}

/// A captured frame may be read only before an excess update has been seen.
#[cfg_attr(verus_keep_ghost, verus_spec(read => ensures hosted_capture_read_rule(overflow, read)))]
pub fn hosted_capture_read_allowed(overflow: bool) -> bool {
    !overflow
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayMode {
    Legacy,
    LegacyCapture,
    Bounded,
    Admitted,
    Capture,
}

/// Only bounded or admitted queues apply sender backpressure.
#[cfg_attr(verus_keep_ghost, verus_spec(bounded => ensures hosted_relay_bounded_rule(mode, bounded)))]
pub fn hosted_relay_bounded(mode: RelayMode) -> bool {
    matches!(mode, RelayMode::Bounded | RelayMode::Admitted)
}

/// Private captured updates bypass the public relay entry observation.
#[cfg_attr(verus_keep_ghost, verus_spec(record => ensures hosted_relay_entry_rule(mode, record)))]
pub fn hosted_relay_entry_observed(mode: RelayMode) -> bool {
    !matches!(mode, RelayMode::Capture | RelayMode::LegacyCapture)
}
