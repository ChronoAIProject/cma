//! Request lanes share the same original provider connection policy.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("native_http_lane_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NativeHttpLane {
    CloseAgent,
    Control,
    Ownership,
    Status,
}

impl NativeHttpLane {
    /// Control and Status share idle streams and Ownership can adopt theirs.
    /// Borrowing an Ownership stream requires absence of an active renewal.
    #[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures native_idle_borrow_rule(self, other, renewal_active, allowed)))]
    pub fn can_borrow_idle_connection_from(self, other: Self, renewal_active: bool) -> bool {
        match (self, other) {
            (Self::Control, Self::Status)
            | (Self::Status, Self::Control)
            | (Self::Ownership, Self::Status | Self::Control) => true,
            (Self::Control | Self::Status, Self::Ownership) => !renewal_active,
            _ => false,
        }
    }
}
