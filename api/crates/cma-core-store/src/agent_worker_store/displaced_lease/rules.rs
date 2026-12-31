//! Decide whether a member may end a lease, and when the ended lease ends.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What a release asks of the stored Agent.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseRelease {
    /// The lease names no owner. Nothing is written.
    Unowned,
    /// The store cannot hold this fence.
    Unreadable,
    Held {
        fence: i64,
    },
}

/// The end of a released lease: this long before the time of the server, but not before `first_ms`.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndedLease {
    pub first_ms: i64,
    pub before_now_ms: i64,
}

// Rule — Only a lease with a named owner is released, and only under its exact fence.
#[cfg_attr(verus_keep_ghost, verus_spec(release => ensures agent_lease_release_rule(owner, fence, release)))]
pub fn lease_release(owner: &str, fence: u64) -> LeaseRelease {
    if owner.is_empty() {
        LeaseRelease::Unowned
    } else if fence > i64::MAX as u64 {
        LeaseRelease::Unreadable
    } else {
        LeaseRelease::Held {
            fence: fence as i64,
        }
    }
}

// Rule — A released lease has ended for every time of the server, and its end is never zero.
#[cfg_attr(verus_keep_ghost, verus_spec(ended => ensures agent_lease_end_rule(ended)))]
pub fn ended_lease() -> EndedLease {
    EndedLease {
        first_ms: 1,
        before_now_ms: 1_000,
    }
}
