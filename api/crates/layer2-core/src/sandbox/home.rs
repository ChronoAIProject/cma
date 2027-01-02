//! Home storage outlives a runtime and transfers with a warm reservation.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;

mod equality;
pub use equality::{same_native_home_pool, same_prepared_home};
#[cfg(verus_keep_ghost)]
pub use equality::{prepared_home_equal, same_prepared_home_result};

use cma_sandbox_domain::home_recovery::{
    claim_is_retained, native_claim_source, received_claim_named,
};
use layer3_adapter::{
    HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt, HomeVolumeRequest,
};
use serde::{Deserialize, Serialize};

use crate::SandboxId;

use super::SandboxModelError;

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(not(verus_keep_ghost), derive(Serialize, Deserialize))]
#[cfg_attr(not(verus_keep_ghost), serde(deny_unknown_fields))]
pub struct SandboxHome {
    pub request: HomeVolumeRequest,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub receipt: Option<HomeVolumeReceipt>,
    #[cfg_attr(not(verus_keep_ghost), serde(default))]
    pub released: bool,
    #[cfg_attr(not(verus_keep_ghost), serde(default, skip_serializing_if = "Option::is_none"))]
    pub native_pool: Option<Box<super::SandboxNativePool>>,
}

impl SandboxHome {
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

    pub fn validate(&self, id: &SandboxId) -> Result<(), SandboxModelError> {
        self.request.validate().map_err(|_| invalid())?;
        if self.request.sandbox_id != id.as_str() {
            return Err(invalid());
        }
        if let Some(receipt) = &self.receipt {
            receipt.validate_for(&self.request).map_err(|_| invalid())?;
        }
        if let Some(native) = &self.native_pool {
            native.validate_for(&self.request)?;
            if self.released && !native.cleaned {
                return Err(invalid());
            }
            if let Some(receipt) = &self.receipt {
                let name = native
                    .claim
                    .as_ref()
                    .and_then(|claim| claim.sandbox_name.as_ref())
                    .ok_or_else(invalid)?;
                if receipt.storage_reference != format!("home-{name}") {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    pub fn bind(&mut self, receipt: HomeVolumeReceipt) -> Result<(), SandboxModelError> {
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
                    .is_none_or(|name| receipt.storage_reference != format!("home-{name}"))
            {
                return Err(invalid());
            }
        }
        self.receipt = Some(receipt);
        Ok(())
    }

    pub fn attachment(&self) -> Option<HomeVolumeAttachment> {
        if self.released {
            return None;
        }
        self.receipt.as_ref().map(|receipt| HomeVolumeAttachment {
            request: self.request.clone(),
            receipt: receipt.clone(),
        })
    }

    /// The current claim for a Home that has not entered cleanup. A detached
    /// Home records its claim in the receipt instead of a reservation record.
    // formal: blocked — Return the native claim until the Home is released or its cleanup starts. | cross-crate call | Sandbox Domain proves claim_is_retained. This function passes the release and cleanup facts and returns the stored claim. | sandbox::custom_runtime::refusal_tests::custom_runtime_rejects_competing_request_or_same_key_with_new_payload
    pub fn retained_native_claim(&self) -> Option<&layer3_adapter::agent_sandbox::NativePoolClaim> {
        let cleanup = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.cleaned, pool.cleanup.is_some()));
        if claim_is_retained(self.released, cleanup) {
            self.native_claim()
        } else {
            None
        }
    }

    // formal: blocked — Select the claim of the pool record, or the claim of a validated receipt. | cross-crate call | Sandbox Domain proves native_claim_source. This function compares the claim request and validates the receipt. | sandbox::custom_runtime::tests::custom_runtime_second_migration_uses_new_effective_source_and_original_lineage
    pub(in crate::sandbox) fn native_claim(
        &self,
    ) -> Option<&layer3_adapter::agent_sandbox::NativePoolClaim> {
        let pool = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.claim.as_ref(), &pool.request));
        let same_request = |claim: &&layer3_adapter::agent_sandbox::NativePoolClaim,
                            request: &_| claim.request == *request;
        native_claim_source(pool, same_request, || {
            let receipt = self.receipt.as_ref()?;
            receipt.validate_for(&self.request).ok()?;
            let origin = receipt.native_authority.as_deref()?;
            let claim = &origin.claim;
            claim.request.validate().ok()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservation_survives_restart_and_cannot_bind_replacement_storage() {
        let id = SandboxId("sandbox-home".into());
        let mut home = SandboxHome::reserve(
            &id,
            HomeVolumePolicy {
                mode: Default::default(),
                storage_class: "storage".into(),
                capacity_gib: 64,
                template_name: "empty".into(),
                template_generation: "seed-generation".into(),
            },
        )
        .unwrap();
        let receipt = HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "home-volume".into(),
            storage_generation: "original".into(),
        };
        home.bind(receipt.clone()).unwrap();
        let encoded = serde_json::to_vec(&home).unwrap();
        let mut reopened: SandboxHome = serde_json::from_slice(&encoded).unwrap();
        assert_eq!(reopened, home);
        reopened.bind(receipt.clone()).unwrap();
        let mut replacement = receipt.clone();
        replacement.storage_generation = "reused-name".into();
        assert!(reopened.bind(replacement).is_err());
        assert!(reopened
            .validate(&SandboxId("other-sandbox".into()))
            .is_err());
        reopened.released = true;
        assert!(reopened.attachment().is_none());
        assert!(reopened.bind(receipt).is_err());
    }
}
