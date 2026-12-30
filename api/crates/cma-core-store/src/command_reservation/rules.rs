#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preflight {
    RequireNonChannel,
    Validate,
    RequireCurrentAuthority,
}

// Rule — Refuse a Channel request before validation and recheck authority just before store admission.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_preflight_rule(result)))]
pub fn preflight() -> (Preflight, Preflight, Preflight) {
    (
        Preflight::RequireNonChannel,
        Preflight::Validate,
        Preflight::RequireCurrentAuthority,
    )
}

// Rule — Only a newly created command wakes the admission worker.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_wake_rule(created, result)))]
pub fn wake_for(created: bool) -> bool {
    created
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReservationPath {
    LockPlatformThenReserve,
    Reserve,
}

// Rule — Only a message holds the platform guard for admission retries.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures reservation_path_rule(message, result)))]
pub fn reservation_path(message: bool) -> ReservationPath {
    if message {
        ReservationPath::LockPlatformThenReserve
    } else {
        ReservationPath::Reserve
    }
}
