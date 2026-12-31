use cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim;
use cma_runtime_wire::home_volume::{HomeVolumeAuthority, HomeVolumeRequest};
use cma_sandbox_contract::native_pool::{CleanupRequest, NativePoolCleanup};
use serde::{Deserialize, Serialize};

use super::SandboxModelError;
use crate::home_custody::{cleanup_claim_matches, NativeClaimIdentity};

/// Every transition is stored before the next provider effect. No native claim
/// can fall back to preparing an ordinary deterministic home after a retry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxNativePool<Request> {
    pub request: Request,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<NativePoolClaim<Request>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleanup: Option<NativePoolCleanup<Request>>,
    #[serde(default)]
    pub cleaned: bool,
}

impl<Request: HomeVolumeAuthority + CleanupRequest> SandboxNativePool<Request> {
    // formal: open — Prove retained claim, exact cleanup identity and cleaned-state refusal order.
    pub fn validate_for(&self, home: &HomeVolumeRequest) -> Result<(), SandboxModelError> {
        let invalid = || SandboxModelError::invalid_value("sandbox.home.native_pool");
        self.request.validate_request().map_err(|_| invalid())?;
        if self.request.home_request() != home {
            return Err(invalid());
        }
        if let Some(claim) = &self.claim {
            if claim.request != self.request
                || claim.name.is_empty()
                || claim.uid.is_empty()
                || claim.resource_version.is_empty()
                || claim.sandbox_name.as_ref().is_some_and(String::is_empty)
            {
                return Err(invalid());
            }
        }
        if let Some(cleanup) = &self.cleanup {
            cleanup.validate().map_err(|_| invalid())?;
            if cleanup.request != self.request
                || !cleanup_claim_matches(
                    self.claim.as_ref().map(|claim| NativeClaimIdentity {
                        name: &claim.name,
                        uid: &claim.uid,
                        sandbox_name: claim.sandbox_name.as_deref(),
                    }),
                    cleanup.claim.as_ref().map(|claim| NativeClaimIdentity {
                        name: &claim.name,
                        uid: &claim.uid,
                        sandbox_name: claim.sandbox_name.as_deref(),
                    }),
                )
            {
                return Err(invalid());
            }
        } else if self.cleaned {
            return Err(invalid());
        }
        Ok(())
    }
}
