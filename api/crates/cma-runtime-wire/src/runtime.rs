use crate::GithubRepositoryScope;
use serde::{Deserialize, Serialize};
use std::{borrow::Borrow, collections::BTreeMap};

mod route;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

#[cfg(verus_keep_ghost)]
include!("runtime_exports_spec.rs");

pub const DEFAULT_HOME_DIRECTORY: &str = "/home/cma";
pub const DEFAULT_SUPERVISOR_PROGRAM: &str = "/usr/local/bin/layer4-runtime";
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_COMMAND_TIMEOUT_SECONDS: u64 = 600;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_TOTAL_TIMEOUT_SECONDS: u64 = 1_800;
#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const DEFAULT_COMMAND_OUTPUT_LIMIT_BYTES: u32 = 32 * 1024;
/// Provider-owned opaque runtime address.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimeHandle(pub String);

impl Serialize for RuntimeHandle {
    // formal: blocked — Emit the complete opaque runtime address. | Serde | Serde encodes the transparent string. | recovery::stale_turn_stop_uses_the_opaque_runtime_address
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for RuntimeHandle {
    // formal: blocked — Decode the complete opaque runtime address. | Serde | Serde decodes the transparent string. | recovery::stale_turn_stop_uses_the_opaque_runtime_address
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

impl RuntimeHandle {
    // formal: no decision — Wrap the supplied opaque runtime address.
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // formal: no decision — Borrow the exact opaque runtime address.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Borrow<String> for RuntimeHandle {
    // formal: no decision — Borrow the exact opaque runtime address.
    fn borrow(&self) -> &String {
        &self.0
    }
}

/// An image reference and the labels resolved from its manifest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeImage {
    pub uri: String,
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
}
/// Non-secret proof that one command completed.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct CommandReceipt {
    pub index: u32,
    pub exit_code: i32,
    pub stdout_sha256: String,
    pub stderr_sha256: String,
}
/// Opaque credential bytes. Debug output is always redacted.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, PartialEq, Eq)]
pub struct RuntimeCredential(String);

impl RuntimeCredential {
    // formal: blocked — Store the complete supplied credential string. | conversion | The generic Into implementation supplies the string. | serde_diagnostics::runtime_credential_keeps_transparent_text_and_redacted_debug
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    // Rule — Borrow the complete credential text without changing its spelling.
    #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures credential_text_rule(self, result)))]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Debug for RuntimeCredential {
    // formal: blocked — Write the fixed redacted diagnostic. | formatting | std::fmt owns the formatter write and its result. | serde_diagnostics::runtime_credential_keeps_transparent_text_and_redacted_debug
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("RuntimeCredential(<redacted>)")
    }
}

impl Serialize for RuntimeCredential {
    // formal: core — Serialize the complete credential as a transparent string. | runtime::RuntimeCredential::expose
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.expose())
    }
}

impl<'de> Deserialize<'de> for RuntimeCredential {
    // formal: blocked — Decode the retained transparent credential string. | serde | Serde owns the string decoder. | serde_diagnostics::runtime_credential_keeps_transparent_text_and_redacted_debug
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

impl From<String> for RuntimeCredential {
    // formal: no decision — Wrap the complete owned credential text.
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for RuntimeCredential {
    // formal: blocked — Copy the complete borrowed credential text. | conversion | String supplies the owned text. | serde_diagnostics::runtime_credential_keeps_transparent_text_and_redacted_debug
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct GithubCredentialRoute {
    pub service_id: String,
    pub catalog_id: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub other_services: Vec<PlatformServiceRoute>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub repository_scope: Option<GithubRepositoryScope>,
}

impl GithubCredentialRoute {
    // formal: core — Require both primary selectors, the optional repository scope and at most 32 admissible service routes. | URL boundary | Validate the optional scope through its URL adapter and use the proved selector and service rules. | runtime::route::other_services_valid
    pub fn is_valid(&self) -> bool {
        route::valid_proxy_selector(&self.service_id)
            && route::valid_proxy_selector(&self.catalog_id)
            && self
                .repository_scope
                .as_ref()
                .is_none_or(|scope| scope.is_valid(&self.service_id))
            && route::other_services_valid(&self.service_id, &self.catalog_id, &self.other_services)
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct PlatformServiceRoute {
    pub service_id: String,
    pub slug: String,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub catalog_id: Option<String>,
}
// Proof build only: empty stand-ins for derives that the product build has.
#[cfg(verus_keep_ghost)]
impl serde::Serialize for CommandReceipt { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for CommandReceipt { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for GithubCredentialRoute { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for GithubCredentialRoute { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl serde::Serialize for PlatformServiceRoute { fn serialize<ProofS: serde::Serializer>(&self, _: ProofS) -> Result<ProofS::Ok, ProofS::Error> { loop {} } }
#[cfg(verus_keep_ghost)]
impl<'de> serde::Deserialize<'de> for PlatformServiceRoute { fn deserialize<ProofD: serde::Deserializer<'de>>(_: ProofD) -> Result<Self, ProofD::Error> { loop {} } }
