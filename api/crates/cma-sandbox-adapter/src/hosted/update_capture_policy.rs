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
