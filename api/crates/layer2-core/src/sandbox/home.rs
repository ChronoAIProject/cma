//! Home storage outlives a runtime and transfers with a warm reservation.

use cma_sandbox_domain::home_recovery::{
    claim_is_retained, native_claim_source, received_home_claim, ReceivedHomeClaim,
};
use layer3_adapter::{
    agent_sandbox::NativePoolClaim, AdapterError, HomeVolumeAttachment, HomeVolumePolicy,
    HomeVolumeReceipt, HomeVolumeRequest,
};
use serde::{Deserialize, Serialize};

use crate::SandboxId;

use super::{store::SandboxStoreError, SandboxModelError};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SandboxHome {
    pub request: HomeVolumeRequest,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<HomeVolumeReceipt>,
    #[serde(default)]
    pub released: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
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
    // formal: no decision — Wrap the exact provider validation detail as a stored Home corruption.
    pub fn retained_native_claim(&self) -> Result<Option<&NativePoolClaim>, SandboxStoreError> {
        self.retained_native_claim_evidence()
            .map_err(|error| SandboxStoreError::Corrupt(error.to_string()))
    }

    /// Read the provider error before adapting it to the store boundary.
    // formal: no decision — Pass the Home's release and cleanup observations to cma_sandbox_domain::home_recovery::claim_is_retained and call SandboxHome::native_claim only when it admits the read. The Layer 2 native_claim_prefers_the_exact_pool_and_validates_a_detached_receipt case covers release and cleanup.
    pub fn retained_native_claim_evidence(&self) -> Result<Option<&NativePoolClaim>, AdapterError> {
        let cleanup = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.cleaned, pool.cleanup.is_some()));
        if claim_is_retained(self.released, cleanup) {
            self.native_claim()
        } else {
            Ok(None)
        }
    }

    // formal: no decision — Pass the actual pool and receipt to cma_sandbox_domain::home_recovery::native_claim_source and received_home_claim, using the named Adapter validation rules and returning the same accepted claim.
    pub(in crate::sandbox) fn native_claim(&self) -> Result<Option<&NativePoolClaim>, AdapterError> {
        let pool = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.claim.as_ref(), &pool.request));
        let same_request = |claim: &&NativePoolClaim, request: &_| claim.request == *request;
        native_claim_source(pool, same_request, || {
            let Some(receipt) = self.receipt.as_ref() else {
                return Ok(None);
            };
            let validation = receipt.validate_for(&self.request);
            let mut authority = None;
            let mut request = None;
            loop {
                match received_home_claim(Some(&validation), authority, request.as_ref())
                    .map_err(Clone::clone)?
                {
                    ReceivedHomeClaim::Refused => return Ok(None),
                    ReceivedHomeClaim::ReadAuthority => {
                        authority = Some(receipt.native_authority.as_deref().map(|origin| {
                            let claim = &origin.claim;
                            (
                                claim,
                                claim.name.as_str(),
                                claim.uid.as_str(),
                                claim.resource_version.as_str(),
                                origin.sandbox_uid.as_str(),
                            )
                        }));
                    }
                    ReceivedHomeClaim::ReadRequest(claim) => {
                        request = Some(claim.request.validate());
                    }
                    ReceivedHomeClaim::Accepted(claim) => return Ok(Some(claim)),
                }
            }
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
