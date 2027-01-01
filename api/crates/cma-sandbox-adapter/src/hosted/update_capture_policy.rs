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


// Rule — The private single-frame capture has no closable receiver.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures hosted_relay_closure_rule(mode, result)))]
pub fn hosted_relay_closure_observed(mode: RelayMode) -> bool {
    !matches!(mode, RelayMode::Capture)
}

// Rule — An ordinary relay selects its originally configured bounded or legacy queue.
#[cfg_attr(verus_keep_ghost, verus_spec(mode => ensures hosted_relay_spawn_rule(bounded, mode)))]
pub fn hosted_relay_spawn_mode(bounded: bool) -> RelayMode {
    if bounded { RelayMode::Bounded } else { RelayMode::Legacy }
}

// Rule — Produce an observation only for an active observer and the exact
// retained correlation. An inactive observer never reads the correlation.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires observer is Some ==> correlation.requires(()) && hosted_relay_correlation_unique(correlation),
    ensures hosted_relay_trace_rule(observer, correlation, result),
))]
pub fn hosted_relay_trace_target<O, C>(
    observer: Option<O>, correlation: impl FnOnce() -> Option<C>,
) -> Option<(O, C)> {
    let observer = observer?;
    let correlation = correlation()?;
    Some((observer, correlation))
}
