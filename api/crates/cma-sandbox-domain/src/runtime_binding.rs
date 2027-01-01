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
    // Rule — Match the exact handle, version and provisioning generation of a retained environment.
    #[cfg_attr(verus_keep_ghost, verus_spec(matches => ensures runtime_environment_rule(self, current, matches)))]
    pub fn same_environment(&self, current: &Self) -> bool {
        self.runtime_id == current.runtime_id
            && self.runtime_version == current.runtime_version
            && self.provision_generation == current.provision_generation
    }

    // Rule — Allow a historical missing boot ID and otherwise require a generation and 32 lowercase hexadecimal bytes.
    #[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_boot_id_shape_rule(self, valid)))]
    pub fn valid_boot_id(&self) -> bool {
        let Some(boot) = &self.boot_id else {
            return true;
        };
        let bytes = boot.as_str().as_bytes();
        self.provision_generation.is_some() && bytes.len() == 32 && bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(valid: bool => ensures valid == binding_digest_byte(*byte)))]
            |byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(byte),
        )
    }
}

// Rule — Compare the complete retained binding including boot and bind time.
#[cfg_attr(verus_keep_ghost, verus_spec(equal => ensures exact_runtime_binding_rule(left, right, equal)))]
pub fn same_runtime_binding(left: &RuntimeBinding, right: &RuntimeBinding) -> bool {
    let same_boot = match (&left.boot_id, &right.boot_id) {
        (None, None) => true,
        (Some(left), Some(right)) => left.as_str() == right.as_str(),
        _ => false,
    };
    same_boot
        && left.runtime_id.as_str() == right.runtime_id.as_str()
        && left.runtime_version.as_str() == right.runtime_version.as_str()
        && left.provision_generation == right.provision_generation
        && left.bound_at.as_str() == right.bound_at.as_str()
}

// Rule — Keep generation high water monotone, preserve known custody on the same runtime, and enforce the minimum for a new handle.
#[cfg_attr(verus_keep_ghost, verus_spec(allowed => ensures runtime_generation_successor_rule(current, next, stored_high_water, next_high_water, allowed)))]
pub fn runtime_generation_successor_allowed(
    current: Option<&RuntimeBinding>,
    next: Option<&RuntimeBinding>,
    stored_high_water: u64,
    next_high_water: u64,
) -> bool {
    if next_high_water < stored_high_water {
        return false;
    }
    let Some(candidate) = next else {
        return true;
    };
    if let Some(current) = current {
        if current.runtime_id.as_str() == candidate.runtime_id.as_str() {
            let same_boot = match (&current.boot_id, &candidate.boot_id) {
                (None, _) => true,
                (Some(current), Some(candidate)) => current.as_str() == candidate.as_str(),
                (Some(_), None) => false,
            };
            let same_generation = match current.provision_generation {
                None => true,
                Some(recorded) => candidate.provision_generation == Some(recorded),
            };
            return same_boot && same_generation;
        }
    }
    match candidate.provision_generation {
        Some(generation) => generation >= stored_high_water,
        None => stored_high_water == 0,
    }
}
