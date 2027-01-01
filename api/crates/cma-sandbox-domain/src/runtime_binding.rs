use cma_types::seconds_from_rfc3339;
use serde::{Deserialize, Serialize};

use crate::lifecycle_metadata::rules::lifecycle_text_has_control;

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

mod wire {
    use super::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub(super) struct RuntimeBinding<Text> {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) boot_id: Option<Text>,
        pub(super) runtime_id: Text,
        pub(super) runtime_version: Text,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pub(super) provision_generation: Option<u64>,
        pub(super) bound_at: Text,
    }
}

impl Serialize for RuntimeBinding {
    // formal: no decision — Retain the Serde runtime binding fields and defaults.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        wire::RuntimeBinding {
            boot_id: self.boot_id.as_ref(),
            runtime_id: &self.runtime_id,
            runtime_version: &self.runtime_version,
            provision_generation: self.provision_generation,
            bound_at: &self.bound_at,
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RuntimeBinding {
    // formal: no decision — Read the Serde runtime binding fields and defaults.
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let stored = wire::RuntimeBinding::deserialize(deserializer)?;
        Ok(Self {
            boot_id: stored.boot_id,
            runtime_id: stored.runtime_id,
            runtime_version: stored.runtime_version,
            provision_generation: stored.provision_generation,
            bound_at: stored.bound_at,
        })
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

/// Compare the complete retained runtime binding.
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

/// Preserve runtime boot and generation custody across an ordinary save.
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

#[cfg_attr(verus_keep_ghost, verus_verify)]
const MAX_RUNTIME_BINDING_TEXT_BYTES: usize = 512;

/// Require the existing Runtime ID and version text, boot identity, and exact binding time.
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_binding_validation_rule(binding, at, valid)))]
pub fn valid_runtime_binding(binding: &RuntimeBinding, at: &str) -> bool {
    binding.valid_boot_id()
        && runtime_binding_text_valid(binding.runtime_id.as_str())
        && runtime_binding_text_valid(binding.runtime_version.as_str())
        && binding.bound_at.as_str() == at
        && seconds_from_rfc3339(binding.bound_at.as_str()).is_some()
}

/// A stored runtime field is nonempty, within the byte cap and free of edge whitespace and controls.
#[allow(
    clippy::needless_as_bytes,
    reason = "Expose the UTF-8 byte count in the proof"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(valid => ensures runtime_binding_text_rule(text, valid)))]
pub fn runtime_binding_text_valid(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    !first.is_whitespace()
        && !chars.next_back().unwrap_or(first).is_whitespace()
        && text.as_bytes().len() <= MAX_RUNTIME_BINDING_TEXT_BYTES
        && !lifecycle_text_has_control(text)
}
