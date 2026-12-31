#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// Start staging when the pending append reaches the entry trigger.
#[cfg_attr(verus_keep_ghost, verus_spec(stage => ensures adoption_entry_trigger(retained, pending, trigger, stage)))]
pub fn reaches_entry_trigger(retained: u64, pending: u64, trigger: u64) -> bool {
    retained.saturating_add(pending) >= trigger
}
