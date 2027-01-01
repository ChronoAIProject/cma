#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod deployment;

pub use deployment::{ReleasedRuntime, ReleasedRuntimeSource};

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleasedLaneRevisions {
    pub agent: u64,
    pub machine: Option<u64>,
}

/// The release a caller captured is no longer current. Retry the admission
/// against a fresh snapshot; nothing was admitted against the stale one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the released runtime changed; retry against the current release")]
pub struct StaleReleasedRuntime;

mod pinned;
pub use pinned::{released_image, PinnedReleasedRuntime};
