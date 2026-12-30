use serde::{Deserialize, Serialize};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("runtime_binding_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeBinding {
    /// Process identity changes even when the provider reuses its runtime handle.
    pub boot_id: Option<String>,
    pub runtime_id: String,
    pub runtime_version: String,
    pub provision_generation: Option<u64>,
    pub bound_at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(
    remote = "RuntimeBinding",
    rename = "RuntimeBinding",
    deny_unknown_fields
)]
struct RuntimeBindingWire {
    /// Process identity changes even when the provider reuses its runtime handle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    boot_id: Option<String>,
    runtime_id: String,
    runtime_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    provision_generation: Option<u64>,
    bound_at: String,
}

impl Serialize for RuntimeBinding {
    // formal: no decision — Retain the Serde runtime binding fields and defaults.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        RuntimeBindingWire::serialize(self, serializer)
    }
}

impl<'de> Deserialize<'de> for RuntimeBinding {
    // formal: no decision — Read the Serde runtime binding fields and defaults.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        RuntimeBindingWire::deserialize(deserializer)
    }
}

impl RuntimeBinding {
    /// Existing runtime environment identity, independent of boot ID or binding timestamp.
    #[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures runtime_environment_rule(self, current, matches)))]
    pub fn same_environment(&self, current: &Self) -> bool {
        self.runtime_id == current.runtime_id
            && self.runtime_version == current.runtime_version
            && self.provision_generation == current.provision_generation
    }

    pub fn valid_boot_id(&self) -> bool {
        self.boot_id.as_ref().is_none_or(|boot| {
            self.provision_generation.is_some()
                && boot.len() == 32
                && boot
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
    }
}
