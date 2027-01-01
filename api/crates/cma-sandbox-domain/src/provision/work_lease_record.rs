use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

/// Finite ownership of one lifecycle step.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxWorkLease {
    pub holder: String,
    pub fence: u64,
    pub expires_at: String,
}

mod wire {
    use super::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct SandboxWorkLease<Text> {
        pub(super) holder: Text,
        pub(super) fence: u64,
        pub(super) expires_at: Text,
    }
}

impl Serialize for SandboxWorkLease {
    // formal: no decision — Borrow the three original fields for Serde in their stored order.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        wire::SandboxWorkLease {
            holder: &self.holder,
            fence: self.fence,
            expires_at: &self.expires_at,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for SandboxWorkLease {
    // formal: no decision — Move the three fields from the strict derived reader into the verified record.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = wire::SandboxWorkLease::deserialize(deserializer)?;
        Ok(Self {
            holder: stored.holder,
            fence: stored.fence,
            expires_at: stored.expires_at,
        })
    }
}
