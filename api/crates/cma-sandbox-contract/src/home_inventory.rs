//! Ordered provider routes for a complete Home inventory.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_inventory_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeInventoryRoute {
    Local,
    Native,
}

impl HomeInventoryRoute {
    // Rule — Advance from the local route to the native route and finish after the native route.
    #[cfg_attr(verus_keep_ghost, verus_spec(result =>
        ensures home_inventory_next_route_rule(self, result),
    ))]
    pub fn next(self) -> Option<Self> {
        match self {
            Self::Local => Some(Self::Native),
            Self::Native => None,
        }
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomeInventoryRowDisposition {
    Accept,
    SkipOverlap,
    OutsideRoute,
    DuplicateVolume,
}

// Rule — Skip an exact prior overlap only outside its route and require a new volume ID within its route.
#[cfg_attr(verus_keep_ghost, verus_spec(disposition =>
    requires home_inventory_has_one_answer(current, recorded_native, same_prior, insert_volume),
    ensures home_inventory_row_rule(current, recorded_native, same_prior, insert_volume, disposition),
))]
pub fn classify_home_inventory_row<F: FnOnce() -> bool, G: FnOnce() -> bool>(
    current: HomeInventoryRoute,
    recorded_native: bool,
    same_prior: F,
    insert_volume: G,
) -> HomeInventoryRowDisposition {
    use HomeInventoryRowDisposition::*;

    if recorded_native != matches!(current, HomeInventoryRoute::Native) {
        if same_prior() {
            SkipOverlap
        } else {
            OutsideRoute
        }
    } else if insert_volume() {
        Accept
    } else {
        DuplicateVolume
    }
}
