use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    model_policy::provider_status_is_running,
    volumes::{self, ProviderVolume},
};

/// Provider image request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderImage {
    pub uri: String,
}

/// OpenSandbox creation request.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(rename_all = "camelCase", deny_unknown_fields))]
pub struct ProviderSandboxRequest {
    /// Internal prepaid authority; never part of an immutable provider request digest.
    #[cfg_attr(not(verus_keep_ghost), serde(skip))]
    pub funded_until: Option<u64>,
    pub image: ProviderImage,
    pub entrypoint: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub resource_limits: BTreeMap<String, String>,
    /// An absent timeout serializes as null; the provider distinguishes it from omission.
    pub timeout: Option<u64>,
    pub metadata: BTreeMap<String, String>,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Vec::is_empty"))]
    pub volumes: Vec<ProviderVolume>,
}

impl ProviderSandboxRequest {
    /// Control-plane lookup key for native allocations, supplied by the caller.
    pub const NATIVE_ALLOCATION_KEY: &'static str = "cma/runtime-allocation-key";

    // formal: core — Apply the existing first-refusal rule to the actual provider volume list. | provider::volumes::verify_provider_volumes
    pub fn validate_volumes(&self) -> Result<(), ProviderError> {
        volumes::validate(&self.volumes).map_err(|detail| ProviderError::Malformed(detail.into()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSandboxStatus {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Forward-compatible provider lifecycle row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderSandbox {
    pub id: String,
    #[serde(default)]
    pub status: Option<ProviderSandboxStatus>,
    #[serde(default)]
    pub metadata: BTreeMap<String, String>,
}

impl ProviderSandbox {
    // formal: core — Check the existing optional provider status with the exact ASCII lifecycle rule. | provider::model_policy::provider_status_is_running
    pub fn is_running(&self) -> bool {
        provider_status_is_running(self.status.as_ref().map(|status| status.state.as_bytes()))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pagination {
    #[serde(default)]
    pub page: u32,
    #[serde(default)]
    pub page_size: u32,
    #[serde(default)]
    pub total_items: u64,
    #[serde(default)]
    pub total_pages: u32,
    #[serde(default)]
    pub has_next_page: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProviderEndpoint {
    pub endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("sandbox provider unreachable: {0}")]
    Unreachable(String),
    #[error("sandbox provider returned {status}: {detail}")]
    Rejected { status: u16, detail: String },
    #[error("sandbox provider response not usable: {0}")]
    Malformed(String),
    #[error("sandbox listing did not end after {pages} pages of {page_size}")]
    Incomplete { pages: u32, page_size: u32 },
    #[error("sandbox provider identity changed: {0}")]
    IdentityMismatch(String),
    #[error("sandbox provider does not support this operation: {0}")]
    Unsupported(String),
}
