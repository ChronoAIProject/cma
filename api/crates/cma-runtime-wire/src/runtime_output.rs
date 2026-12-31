use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
/// An immutable native output position, scoped again by the durable Agent generation.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeOutputSource {
    pub stream_id: String,
    pub cursor: u64,
    pub native_conversation_id: String,
    pub payload_sha256: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "RuntimeOutputSource",
    rename = "RuntimeOutputSource",
    deny_unknown_fields
)]
struct RuntimeOutputSourceWire {
    stream_id: String,
    cursor: u64,
    native_conversation_id: String,
    payload_sha256: String,
}

impl Serialize for RuntimeOutputSource {
    // formal: blocked — Emit the existing output source record. | Serde | The remote derive owns the field encoding. | stale_turn_evidence::sealed_output_keeps_exact_serde_shape
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RuntimeOutputSourceWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for RuntimeOutputSource {
    // formal: blocked — Decode the existing output source record. | Serde | The remote derive owns the field decoder. | stale_turn_evidence::sealed_output_keeps_exact_serde_shape
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RuntimeOutputSourceWire::deserialize(deserializer)
    }
}
