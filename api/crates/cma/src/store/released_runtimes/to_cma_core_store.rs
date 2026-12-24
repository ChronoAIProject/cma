//! Definitions that move to `cma-core-store`.

use super::*;

/// What an admission fence found in the caller's transaction.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LaneFence {
    /// The captured release is the lane's active one; the fence is written.
    Active,
    /// The lane's active release is no longer the captured one.
    Moved,
    /// Another open transaction holds the lane record: nothing is decided.
    Contended,
}

impl LaneFence {
    /// For a caller that repeats its whole operation on any fence it lost.
    pub(crate) fn held(self) -> Result<(), SandboxStoreError> {
        match self {
            Self::Active => Ok(()),
            Self::Moved | Self::Contended => Err(SandboxStoreError::Conflict),
        }
    }
}
