//! Home storage outlives a runtime and transfers with a warm reservation.

mod equality;
pub use equality::{same_native_home_pool, same_prepared_home_views, PreparedHome, PreparedNativeHomePool};
#[cfg(verus_keep_ghost)]
pub use equality::{prepared_home_equal, same_prepared_home_result};

use cma_sandbox_domain::home_recovery::{
    claim_is_retained, native_claim_source, received_home_claim,
    ReceivedHomeClaim,
};
use cma_sandbox_domain::retained_home_validation::attachment_evidence;
use layer3_adapter::agent_sandbox::retained_native_request_matches;
use layer3_adapter::{
    agent_sandbox::{
        retained_native_claim_fields, retained_native_cleanup_observation,
        retained_native_request_fields, retained_native_request_matches,
    },
    home_validation::{
        HomeReceiptCheck, HomeValidationRefusal, NativeHomeCheck, validate_home_record,
    },
    observe_prepared_volume_receipt, HomeVolumeAttachment, HomeVolumePolicy, HomeVolumeReceipt,
    HomeVolumeRequest,
};
use serde::{Deserialize, Serialize};

use crate::SandboxId;

use super::SandboxModelError;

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

/// Borrow the stored Home and read each original provider authority once.
// formal: blocked — Observe every field of the original Home and optional native pool. | k8s-openapi and BTreeMap traversal | Borrow the record fields and use the provider-owned observations for request, Claim, and cleanup. | prepared_home_equality::native_pool_preserves_the_complete_reservation
pub fn observe_prepared_home(home: Option<&SandboxHome>) -> Option<PreparedHome<'_>> {
    home.map(|SandboxHome { request, receipt, released, native_pool }| PreparedHome {
        request,
        receipt: receipt.as_ref().map(observe_prepared_volume_receipt),
        released: *released,
        native_pool: native_pool.as_deref().map(
            |super::SandboxNativePool { request, claim, cleanup, cleaned }| PreparedNativeHomePool {
                request: retained_native_request_fields(request),
                claim: claim.as_ref().map(retained_native_claim_fields),
                cleanup: cleanup.as_ref().map(retained_native_cleanup_observation),
                cleaned: *cleaned,
            },
        ),
    })
}

/// Compare both original optional Homes as recorded.
// formal: core — Compare both complete Home observations using the same optional-field and native custody decision. | sandbox::home::equality::same_prepared_home_views
pub fn same_prepared_home(left: Option<&SandboxHome>, right: Option<&SandboxHome>) -> bool {
    let left = observe_prepared_home(left);
    let right = observe_prepared_home(right);
    same_prepared_home_views(left.as_ref(), right.as_ref())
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

    // formal: open — Provider request and receipt validation and model error mapping remain synchronous boundaries. | layer3_adapter::home_validation::validate_home_record proves the order and exact storage identity. | home_validation::home_validation_keeps_first_error_and_exact_storage
    pub fn validate(&self, id: &SandboxId) -> Result<(), SandboxModelError> {
        validate_home_record(
            || self.request.validate().is_ok(),
            (self.request.sandbox_id.as_str(), id.as_str()),
            self.receipt.as_ref().map(|receipt| HomeReceiptCheck {
                validate: move || receipt.validate_for(&self.request).is_ok(),
                storage: receipt.storage_reference.as_bytes(),
            }),
            self.native_pool.as_deref().map(|native| NativeHomeCheck {
                validate: move || native.validate_for(&self.request).err(),
                cleaned: native.cleaned,
                assigned: native
                    .claim
                    .as_ref()
                    .and_then(|claim| claim.sandbox_name.as_deref())
                    .map(str::as_bytes),
            }),
            self.released,
        )
        .map_err(|refusal| match refusal {
            HomeValidationRefusal::Native(error) => error,
            _ => invalid(),
        })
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

    // formal: blocked — Borrow only the original receipt of an unreleased Home. | cross-crate receipt selection and cloning | home_attachment_receipt selects the original payload before cloning the request and receipt. | sandbox::home::attachment_tests::attachment_uses_exact_unreleased_receipt
    pub fn attachment(&self) -> Option<HomeVolumeAttachment> {
        cma_sandbox_domain::bootstrap_inputs::home_attachment_receipt(
            self.released,
            self.receipt.as_ref(),
        )
        .map(|receipt| HomeVolumeAttachment {
            request: self.request.clone(),
            receipt: receipt.clone(),
        })
    }

    /// The current claim for a Home that has not entered cleanup. A detached
    /// Home records its claim in the receipt instead of a reservation record.
    // formal: no decision — Pass the Home's release and cleanup observations to cma_sandbox_domain::home_recovery::claim_is_retained and call SandboxHome::native_claim only when it admits the read. The Layer 2 native_claim_prefers_the_exact_pool_and_validates_a_detached_receipt case covers release and cleanup.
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

    // formal: no decision — Pass the actual pool and receipt to cma_sandbox_domain::home_recovery::native_claim_source and received_home_claim, using the named Adapter validation rules and returning the same accepted claim.
    pub(in crate::sandbox) fn native_claim(
        &self,
    ) -> Option<&layer3_adapter::agent_sandbox::NativePoolClaim> {
        let pool = self
            .native_pool
            .as_ref()
            .map(|pool| (pool.claim.as_ref(), &pool.request));
        let same_request = |claim: &&layer3_adapter::agent_sandbox::NativePoolClaim,
                            request: &_| {
            retained_native_request_matches(&claim.request, request)
        };
        native_claim_source(pool, same_request, || {
            let receipt = self.receipt.as_ref()?;
            let validation = receipt.validate_for(&self.request);
            let mut authority = None;
            let mut request = None;
            loop {
                match received_home_claim(Some(&validation), authority, request.as_ref()) {
                    ReceivedHomeClaim::Refused => return None,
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
                    ReceivedHomeClaim::Accepted(claim) => return Some(claim),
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
    fn native_claim_prefers_the_exact_pool_and_validates_a_detached_receipt() {
        let id = SandboxId("sandbox-home".into());
        let mut home = crate::sandbox::runtime_update_test_support::home(&id);
        let expected = home.native_claim().unwrap().clone();
        assert_eq!(home.retained_native_claim(), Some(&expected));
        home.released = true;
        assert_eq!(home.retained_native_claim(), None);
        home.released = false;
        home.native_pool.as_mut().unwrap().cleaned = true;
        assert_eq!(home.retained_native_claim(), None);
        home.native_pool.as_mut().unwrap().cleaned = false;
        home.native_pool
            .as_mut()
            .unwrap()
            .claim
            .as_mut()
            .unwrap()
            .request
            .runtime_generation += 1;
        assert_eq!(
            home.native_claim(),
            None,
            "a conflicting pool may not fall through to its receipt"
        );
        home.native_pool = None;
        assert_eq!(home.native_claim(), Some(&expected));
        home.receipt.as_mut().unwrap().request_sha256 = "bad".into();
        assert_eq!(home.native_claim(), None);
        let receipt = home.receipt.as_mut().unwrap();
        receipt.request_sha256 = home.request.computed_sha256();
        receipt
            .native_authority
            .as_mut()
            .unwrap()
            .claim
            .request
            .runtime_generation = 0;
        assert_eq!(home.native_claim(), None);
    }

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
        assert_eq!(home.attachment(), None);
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
        let attached = reopened.attachment().unwrap();
        assert_eq!(attached.request, reopened.request);
        assert_eq!(attached.receipt, receipt);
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

#[cfg(test)]
mod attachment_tests {
    use super::*;

    #[test]
    fn attachment_uses_exact_unreleased_receipt() {
        let mut home = SandboxHome::reserve(&SandboxId("sandbox-fixture".into()), HomeVolumePolicy {
            mode: Default::default(), storage_class: "storage".into(), capacity_gib: 10,
            template_name: "template".into(), template_generation: "generation".into(),
        }).unwrap();
        assert!(home.attachment().is_none());
        let receipt = HomeVolumeReceipt {
            native_authority: None,
            volume_id: home.request.volume_id.clone(),
            request_sha256: home.request.computed_sha256(),
            storage_reference: "home-fixture".into(), storage_generation: "generation-fixture".into(),
        };
        home.bind(receipt.clone()).unwrap();
        assert_eq!(home.attachment(), Some(HomeVolumeAttachment { request: home.request.clone(), receipt }));
        home.released = true;
        assert!(home.attachment().is_none());
    }
}
