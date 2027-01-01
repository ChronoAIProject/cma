//! Decide whether the parents of a restarted Agent still hold when it becomes ready.

use crate::restart_ready_custody::RestartReadyGuards;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("restart_ready_finish_spec.rs");

// Rule — A Restart finishes only when its parents and its checkout passed their guards and the runtime is the one that it came from. The runtime is compared only under the right parents.
#[cfg_attr(verus_keep_ghost, verus_spec(held =>
    requires runtime.requires(()), !(runtime.ensures((), true) && runtime.ensures((), false)),
    ensures restart_finish_rule(guards, runtime, held),
))]
pub fn restart_parents_hold<F: FnOnce() -> bool>(guards: &RestartReadyGuards, runtime: F) -> bool {
    guards.parent && runtime() && guards.checkout
}
