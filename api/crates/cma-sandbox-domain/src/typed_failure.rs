use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedFailure {
    pub class: String,
    pub detail: String,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "TypedFailure", rename = "TypedFailure", deny_unknown_fields)]
struct TypedFailureWire {
    class: String,
    detail: String,
}

impl Serialize for TypedFailure {
    // formal: no decision — Encode the original failure class and detail through Serde.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TypedFailureWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for TypedFailure {
    // formal: no decision — Decode the original two-field failure through Serde.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        TypedFailureWire::deserialize(deserializer)
    }
}
