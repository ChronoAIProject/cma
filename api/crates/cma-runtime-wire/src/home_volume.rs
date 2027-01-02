#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("home_volume_spec.rs");

// Rule — Require a nonempty identifier of at most 256 UTF-8 bytes, free of
// Unicode control characters and edge whitespace.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == volume_identifier_rule(value)))]
pub fn identifier(value: &str) -> bool {
    crate::bounded_text::valid(value, 256, true)
}

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AdapterError, Result};

/// Opaque configured provider scope, captured before any physical allocation.
/// Its digest never exposes provider endpoints or credentials to domain storage.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(transparent))]
pub struct HomeVolumeScope(String);

impl HomeVolumeScope {
    // Rule — Borrow the exact retained provider scope text.
    #[cfg_attr(verus_keep_ghost, verus_spec(text => ensures volume_scope_view(self, text)))]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn from_authority(provider: &str, components: &[&str]) -> Result<Self> {
        if !identifier(provider)
            || components.is_empty()
            || components.iter().any(|value| {
                value.is_empty() || value.len() > 8_192 || value.chars().any(char::is_control)
            })
        {
            return Err(invalid("home provider scope is unavailable"));
        }
        let mut digest = Sha256::new();
        digest.update(b"cma-home-provider-scope-v1\0");
        for value in std::iter::once(provider).chain(components.iter().copied()) {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        Ok(Self(format!("{:x}", digest.finalize())))
    }

    // formal: core — Require the exact provider scope spelling. | owned rejection message | Check the original scope text with the verified lowercase 64-byte rule. | runtime_ledger_maintenance::valid_sha256
    pub fn validate(&self) -> Result<()> {
        if !crate::runtime_ledger_maintenance::valid_sha256(&self.0) {
            return Err(invalid("home provider scope is invalid"));
        }
        Ok(())
    }
}

/// Legacy serialized policies omit the mode, preserving their hashes and routing.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "snake_case"))]
pub enum HomeVolumeMode {
    #[default]
    LegacySnapshot,
    NativeVctEmptyV1,
    NativeVctFullHomeV2,
}
impl HomeVolumeMode {
    fn is_legacy(&self) -> bool {
        *self == Self::LegacySnapshot
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeVolumePolicy {
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "HomeVolumeMode::is_legacy"))]
    pub mode: HomeVolumeMode,
    pub storage_class: String,
    pub capacity_gib: u32,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "String::is_empty"))]
    pub template_name: String,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "String::is_empty"))]
    pub template_generation: String,
}

impl HomeVolumePolicy {
    /// Rule — Only either recorded native layout uses controller-owned storage.
    #[cfg_attr(verus_keep_ghost, verus_spec(native => ensures home_native_layout_result(self.mode, native)))]
    pub fn is_native_vct(&self) -> bool {
        matches!(
            self.mode,
            HomeVolumeMode::NativeVctEmptyV1 | HomeVolumeMode::NativeVctFullHomeV2
        )
    }

    /// Persisted layout decides the mount, including after a default changes.
    pub fn mounts_full_home(&self) -> bool {
        self.mode == HomeVolumeMode::NativeVctFullHomeV2
    }

    pub fn mount_path<'a>(&self, user_home: &'a str) -> &'a str {
        if self.mounts_full_home() {
            "/home"
        } else {
            user_home
        }
    }

    pub fn native_layout(&self) -> Option<&'static str> {
        match self.mode {
            HomeVolumeMode::LegacySnapshot => None,
            HomeVolumeMode::NativeVctEmptyV1 => Some("native-vct-empty-v1"),
            HomeVolumeMode::NativeVctFullHomeV2 => Some("native-vct-full-home-v2"),
        }
    }

    // formal: no decision — Return the exact refusal from cma_runtime_wire::home_volume::home_volume_validation as the existing wire error.
    pub fn validate(&self) -> Result<()> {
        home_volume_validation(self, None).map_or(Ok(()), |detail| Err(invalid(detail)))
    }
}

/// Must be recorded before allocation. A retry keeps the same identity and policy.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct HomeVolumeRequest {
    pub volume_id: String,
    pub sandbox_id: String,
    pub policy: HomeVolumePolicy,
    /// Recorded before allocation; absent historical requests belong to the
    /// original local store, never whichever provider is the current default.
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub scope: Option<HomeVolumeScope>,
}

impl HomeVolumeRequest {
    // formal: no decision — Return the exact refusal from cma_runtime_wire::home_volume::home_volume_validation as the existing wire error.
    pub fn validate(&self) -> Result<()> {
        home_volume_validation(
            &self.policy,
            Some((&self.volume_id, &self.sandbox_id, self.scope.as_ref())),
        )
        .map_or(Ok(()), |detail| Err(invalid(detail)))
    }

    pub fn computed_sha256(&self) -> String {
        let mut digest = Sha256::new();
        digest.update(b"cma-home-volume-v1\0");
        for value in [
            &self.volume_id,
            &self.sandbox_id,
            &self.policy.storage_class,
            &self.policy.template_name,
            &self.policy.template_generation,
        ] {
            digest.update((value.len() as u64).to_be_bytes());
            digest.update(value.as_bytes());
        }
        digest.update(self.policy.capacity_gib.to_be_bytes());
        // Preserve every historical request digest exactly when scope is absent.
        if let Some(scope) = &self.scope {
            digest.update(b"cma-home-request-scope-v1\0");
            digest.update(scope.0.as_bytes());
        }
        match self.policy.mode {
            HomeVolumeMode::LegacySnapshot => {}
            HomeVolumeMode::NativeVctEmptyV1 => digest.update(b"cma-native-vct-empty-v1\0"),
            HomeVolumeMode::NativeVctFullHomeV2 => digest.update(b"cma-native-vct-full-home-v2\0"),
        }
        format!("{:x}", digest.finalize())
    }
}

/// Rule — Qualify the policy first, then the optional provider scope and both allocation identifiers when validating a request.
#[cfg_attr(verus_keep_ghost, verus_spec(refusal => ensures
    home_volume_validation_result(policy, allocation, refusal),
))]
pub fn home_volume_validation(
    policy: &HomeVolumePolicy,
    allocation: Option<(&str, &str, Option<&HomeVolumeScope>)>,
) -> Option<&'static str> {
    if policy.capacity_gib < 1
        || policy.capacity_gib > 1_024
        || !identifier(&policy.storage_class)
        || match policy.mode {
            HomeVolumeMode::LegacySnapshot => {
                !identifier(&policy.template_name) || !identifier(&policy.template_generation)
            }
            HomeVolumeMode::NativeVctEmptyV1 | HomeVolumeMode::NativeVctFullHomeV2 => {
                !policy.template_name.is_empty() || !policy.template_generation.is_empty()
            }
        }
    {
        return Some("home storage policy is invalid");
    }
    let Some((volume, sandbox, scope)) = allocation else {
        return None;
    };
    if let Some(scope) = scope {
        if !crate::runtime_ledger_maintenance::valid_sha256(scope.as_str()) {
            return Some("home provider scope is invalid");
        }
    }
    if !identifier(volume) || !identifier(sandbox) {
        return Some("home allocation lineage is invalid");
    }
    None
}

fn invalid(detail: &str) -> AdapterError {
    AdapterError::Rejected(detail.into())
}
