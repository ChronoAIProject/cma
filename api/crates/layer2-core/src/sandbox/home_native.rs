use layer3_adapter::{
    HomeVolumeRequest,
    agent_sandbox::{
        NativePoolClaim, NativePoolClaimRequest, NativePoolCleanup, retained_native_request_fields,
    },
    home_validation::{
        NativeClaimCheck, NativeClaimIdentity, NativeCleanupCheck, validate_native_home_record,
    },
};
use serde::{Deserialize, Serialize};

use super::SandboxModelError;

/// Every transition is stored before the next provider effect. No native claim
/// can fall back to preparing an ordinary deterministic home after a retry.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxNativePool {
    pub request: NativePoolClaimRequest,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub claim: Option<NativePoolClaim>,
    #[cfg_attr(
        not(verus_keep_ghost),
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub cleanup: Option<NativePoolCleanup>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub cleaned: bool,
}

impl SandboxNativePool {
    // formal: open — Provider request and cleanup validators and model error mapping remain synchronous boundaries. | layer3_adapter::home_validation::validate_native_home_record proves the original Home, Claim and cleanup identity in refusal order. | home_validation::native_pool_validation_keeps_recorded_authority
    pub fn validate_for(&self, home: &HomeVolumeRequest) -> Result<(), SandboxModelError> {
        validate_native_home_record(
            || self.request.validate().is_ok(),
            retained_native_request_fields(&self.request),
            (&self.request.home, home),
            self.claim.as_ref().map(|claim| NativeClaimCheck {
                request_fields: retained_native_request_fields(&claim.request),
                identity: NativeClaimIdentity {
                    name: &claim.name,
                    uid: &claim.uid,
                    assigned: claim.sandbox_name.as_deref(),
                },
                resource_version: &claim.resource_version,
            }),
            self.cleanup.as_ref().map(|cleanup| NativeCleanupCheck {
                validate: move || cleanup.validate().is_ok(),
                request_fields: retained_native_request_fields(&cleanup.request),
                claim: cleanup.claim.as_ref().map(|claim| NativeClaimIdentity {
                    name: &claim.name,
                    uid: &claim.uid,
                    assigned: claim.sandbox_name.as_deref(),
                }),
            }),
            self.cleaned,
        )
        .map_err(|_| SandboxModelError::invalid_value("sandbox.home.native_pool"))
    }
}
