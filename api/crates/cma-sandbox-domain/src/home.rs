//! Home storage outlives a runtime and transfers with a warm reservation.

use cma_runtime_wire::agent_sandbox::pool::claim::NativePoolClaim;
use cma_runtime_wire::home_volume::{
    HomeVolumeAttachment, HomeVolumeAuthority, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};
use cma_sandbox_contract::native_pool::CleanupRequest;
use serde::{Deserialize, Serialize};

use cma_types::SandboxId;

use crate::home_custody::{
    home_storage_reference_matches, native_claim_visible, retained_home_attachment,
    validate_home_sandbox, validate_native_home_storage, NativeClaimState,
};
use crate::home_native::SandboxNativePool;
use crate::home_recovery::{native_claim_source, received_claim_named};
use crate::SandboxModelError;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, bound(deserialize = "Request: Deserialize<'de>"))]
pub struct SandboxHome<Request> {
    pub request: HomeVolumeRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<HomeVolumeReceipt<Request>>,
    #[serde(default)]
    pub released: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub native_pool: Option<Box<SandboxNativePool<Request>>>,
}

impl<Request: HomeVolumeAuthority + CleanupRequest + Clone> SandboxHome<Request> {
    // formal: open — Prove exact reservation shape, including its fresh UUID text, before validation.
    pub fn reserve(id: &SandboxId, policy: HomeVolumePolicy) -> Result<Self, SandboxModelError> {
        let home = Self {
            request: HomeVolumeRequest {
                scope: None,
                volume_id: format!("home_{}", uuid::Uuid::new_v4().simple()),
                sandbox_id: id.to_string(),
                policy,
            },
            receipt: None,
            released: false,
            native_pool: None,
        };
        home.validate(id)?;
        Ok(home)
    }

    // formal: core — Validate the original request and receipt with their providers. Keep native validation ahead of the exact release and storage checks. | home_custody::validate_native_home_storage
    pub fn validate(&self, id: &SandboxId) -> Result<(), SandboxModelError> {
        self.request.validate().map_err(|_| invalid())?;
        validate_home_sandbox(&self.request.sandbox_id, id.as_str())?;
        if let Some(receipt) = &self.receipt {
            receipt.validate_for(&self.request).map_err(|_| invalid())?;
        }
        if let Some(native) = &self.native_pool {
            native.validate_for(&self.request)?;
            let assigned = native
                .claim
                .as_ref()
                .and_then(|claim| claim.sandbox_name.as_deref())
                .map(str::as_bytes);
            let storage = self
                .receipt
                .as_ref()
                .map(|receipt| receipt.storage_reference.as_bytes());
            validate_native_home_storage(self.released, native.cleaned, assigned, storage)?;
        }
        Ok(())
    }

    // formal: open — Prove current receipt equality and native custody before installing the original receipt.
    pub fn bind(&mut self, receipt: HomeVolumeReceipt<Request>) -> Result<(), SandboxModelError> {
        receipt.validate_for(&self.request).map_err(|_| invalid())?;
        if self.released
            || self
                .receipt
                .as_ref()
                .is_some_and(|current| current != &receipt)
        {
            return Err(invalid());
        }
        if let Some(native) = &self.native_pool {
            native.validate_for(&self.request)?;
            if native.cleaned
                || native.cleanup.is_some()
                || native
                    .claim
                    .as_ref()
                    .and_then(|c| c.sandbox_name.as_ref())
                    .is_none_or(|name| {
                        !home_storage_reference_matches(
                            Some(name.as_bytes()),
                            receipt.storage_reference.as_bytes(),
                        )
                    })
            {
                return Err(invalid());
            }
        }
        self.receipt = Some(receipt);
        Ok(())
    }

    // formal: core — Clone only the retained request and receipt selected by the attachment rule. | home_custody::retained_home_attachment
    pub fn attachment(&self) -> Option<HomeVolumeAttachment<Request>> {
        let (request, receipt) =
            retained_home_attachment(self.released, &self.request, self.receipt.as_ref())?;
        Some(HomeVolumeAttachment {
            request: request.clone(),
            receipt: receipt.clone(),
        })
    }

    /// The current claim for a Home that has not entered cleanup. A detached
    /// Home records its claim in the receipt instead of a reservation record.
    // formal: core — Check the retained release and cleanup fields before selecting the native Claim. | home_custody::native_claim_visible
    pub fn retained_native_claim(&self) -> Option<&NativePoolClaim<Request>> {
        let pool = self.native_pool.as_deref().map(|pool| NativeClaimState {
            cleaned: pool.cleaned,
            cleanup_started: pool.cleanup.is_some(),
        });
        if !native_claim_visible(self.released, pool) {
            return None;
        }
        self.native_claim()
    }

    // formal: core — A retained pool record decides first. Otherwise validate the receipt and return only its exact named Claim. | home_recovery::native_claim_source
    pub fn native_claim(&self) -> Option<&NativePoolClaim<Request>> {
        let pool = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.claim.as_ref(), &pool.request));
        let same_request = |claim: &&NativePoolClaim<Request>, request: &Request| {
            claim.request == *request
        };
        native_claim_source(pool, same_request, || {
            let receipt = self.receipt.as_ref()?;
            receipt.validate_for(&self.request).ok()?;
            let origin = receipt.native_authority.as_deref()?;
            let claim = &origin.claim;
            claim.request.validate_request().ok()?;
            received_claim_named(
                &claim.name,
                &claim.uid,
                &claim.resource_version,
                &origin.sandbox_uid,
            )
            .then_some(claim)
        })
    }
}

fn invalid() -> SandboxModelError {
    SandboxModelError::invalid_value("sandbox.home")
}
