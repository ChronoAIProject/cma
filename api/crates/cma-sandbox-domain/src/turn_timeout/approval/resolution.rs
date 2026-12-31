//! How an external approval ended.
use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalResolution {
    Approved,
    Denied,
    Expired,
    Disconnected,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "ApprovalResolution",
    rename = "ApprovalResolution",
    rename_all = "snake_case"
)]
enum ApprovalResolutionWire {
    Approved,
    Denied,
    Expired,
    Disconnected,
}

impl Serialize for ApprovalResolution {
    // formal: no decision — Use the Serde-derived tags for the stored resolution.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ApprovalResolutionWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ApprovalResolution {
    // formal: no decision — Use the Serde-derived tags for the stored resolution.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ApprovalResolutionWire::deserialize(deserializer)
    }
}
