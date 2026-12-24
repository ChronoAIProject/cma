//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Clone, Copy)]
pub(in crate::store) enum Decision {
    Allowed,
    Refused,
    Pending,
}

impl Decision {
    pub(in crate::store) fn require(self) -> Result<(), SandboxStoreError> {
        match self {
            Self::Allowed => Ok(()),
            Self::Refused => Err(SandboxStoreError::Conflict),
            Self::Pending => Err(SandboxStoreError::Unavailable(
                "frozen Launch Profile erasure has not finished retaining its pins".into(),
            )),
        }
    }
    pub(super) fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Refused, _) | (_, Self::Refused) => Self::Refused,
            (Self::Pending, _) | (_, Self::Pending) => Self::Pending,
            _ => Self::Allowed,
        }
    }
}
