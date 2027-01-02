//! Which remains of a retired Sandbox keep its row from being removed.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("rules_spec.rs");

/// What the row of a Sandbox says about its end.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct Remains {
    pub retired: bool,
    pub runtime: bool,
    pub suspended_runtime: bool,
    pub home: bool,
    pub superseded_home: bool,
}

/// Why the row of a Sandbox stays.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemovalHold {
    /// The Sandbox is not retired.
    Open,
    /// It is retired, but the row still names a runtime or an unreleased home.
    Remains,
    /// Nothing physical is left, but its archive holds.
    Archive,
}

/// A row may go only when the Sandbox is retired, nothing physical remains and its archive holds
/// nothing. The archive is read last.
#[cfg_attr(verus_keep_ghost, verus_spec(hold =>
    requires archive_is_readable(remains, archive),
    ensures erasure_removal_rule(remains, archive, hold),
))]
pub fn removal_hold<A: FnOnce() -> bool>(remains: Remains, archive: A) -> Option<RemovalHold> {
    if !remains.retired {
        return Some(RemovalHold::Open);
    }
    if remains.runtime || remains.suspended_runtime || remains.home || remains.superseded_home {
        return Some(RemovalHold::Remains);
    }
    if archive() {
        Some(RemovalHold::Archive)
    } else {
        None
    }
}

/// Return whether any retained Home still needs release.
#[cfg_attr(verus_keep_ghost, verus_spec(unreleased =>
    ensures erasure_home_release_rule(releases@, unreleased),
))]
pub fn unreleased_home(releases: &[bool]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= releases.len(),
            forall |i: int| 0 <= i < index ==> #[trigger] releases@[i],
        decreases releases.len() - index
    ))]
    while index < releases.len() {
        if !releases[index] {
            return true;
        }
        index += 1;
    }
    false
}
