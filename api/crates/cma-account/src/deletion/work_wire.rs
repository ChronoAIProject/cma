//! Serde representation of the account receipt's work fields.

use super::{ErasureLease, ErasureWork};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

#[derive(Serialize, Deserialize)]
#[serde(remote = "ErasureLease", rename = "ErasureLease", deny_unknown_fields)]
struct ErasureLeaseWire {
    holder: String,
    fence: u64,
    token: String,
    expires_at: String,
}

impl Serialize for ErasureLease {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureLeaseWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureLease {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ErasureLeaseWire::deserialize(deserializer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "ErasureWork", rename = "ErasureWork", deny_unknown_fields)]
struct ErasureWorkWire {
    ready_at: String,
    attempts: u32,
    next_fence: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lease: Option<ErasureLease>,
}

impl Serialize for ErasureWork {
    // formal: blocked — The Serde Serializer applies the original named wire fields and tags.
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ErasureWorkWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for ErasureWork {
    // formal: blocked — The Serde Deserializer restores the original wire fields and tags.
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        ErasureWorkWire::deserialize(deserializer)
    }
}
