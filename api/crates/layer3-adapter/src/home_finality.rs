//! Verified lifecycle of the original namespaced home claim.
//! Physical volume and disk reclamation remain the storage provider's responsibility.
use crate::{AdapterError, HomeVolumeAttachment, HomeVolumeScope, Result};
use cma_sandbox_contract::home_finality::{
    home_provision_original, home_provision_validation, HomeProvisionAction,
    HomeProvisionObservation,
};
use serde::{Deserialize, Serialize};

/// The actual successful original PVC POST response. A later GET cannot create it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeProvisionReceipt {
    pub(crate) provider_scope: HomeVolumeScope,
    pub(crate) home: HomeVolumeAttachment,
    pub(crate) operation_id: String,
    pub(crate) creation_resource_version: String,
    pub(crate) creation_response_sha256: String,
}
impl HomeProvisionReceipt {
    pub fn provider_scope(&self) -> &HomeVolumeScope {
        &self.provider_scope
    }
    pub fn home(&self) -> &HomeVolumeAttachment {
        &self.home
    }
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
    // formal: blocked — Qualify the returned receipt after its original provider validation. | cross-crate Contract | home_provision_original binds validation, full request, original operation and exact provider scope. | provider::home_volumes::original_claim::tests::original_home_receipt_matches_only_its_admitted_request
    pub fn matches_original(&self, request: &crate::HomeVolumeRequest, operation: &str) -> bool {
        home_provision_original(
            self.validate(),
            (self.operation_id(), operation),
            &self.home().request,
            request,
            self.home().receipt.native_authority.is_some(),
            self.provider_scope().as_str(),
        )
    }

    // formal: blocked — Validate the original provider scope, Home and creation acknowledgement in order. | scope and Home allocation validation | home_provision_validation retains decoded errors and tests the actual scope, identifiers and digest before success. | provider::home_volumes::original_claim::tests::original_home_receipt_matches_only_its_admitted_request
    pub fn validate(&self) -> Result<()> {
        use HomeProvisionAction as Action;
        use HomeProvisionObservation as Observation;
        let mut observation =
            Observation::Scope(self.provider_scope.validate().map_err(Into::into));
        loop {
            observation = match home_provision_validation(observation) {
                Action::ReadAttachment => {
                    Observation::Attachment(self.home.validate_for(&self.home.request.sandbox_id))
                }
                Action::ReadIdentity => Observation::Identity {
                    provider_scope: self.provider_scope.as_str(),
                    request_scope: self
                        .home
                        .request
                        .scope
                        .as_ref()
                        .map(HomeVolumeScope::as_str),
                    operation: &self.operation_id,
                    resource_version: &self.creation_resource_version,
                    response_digest: &self.creation_response_sha256,
                },
                Action::Refuse(error) => return Err(error),
                Action::ForeignScope => {
                    return Err(AdapterError::Rejected(
                        "home creation receipt has another provider scope".into(),
                    ))
                }
                Action::InvalidIdentity => {
                    return Err(AdapterError::Rejected(
                        "original home creation acknowledgement is invalid".into(),
                    ))
                }
                Action::Ready => return Ok(()),
            };
        }
    }
}

/// Persisted after an acknowledged DELETE fenced by the original PVC UID and current RV.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeDeleteReceipt {
    pub(crate) original: HomeProvisionReceipt,
    pub(crate) operation_id: String,
    pub(crate) resource_version: String,
    pub(crate) response_sha256: String,
}
impl HomeDeleteReceipt {
    pub fn original(&self) -> &HomeProvisionReceipt {
        &self.original
    }
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
    pub fn validate(&self) -> Result<()> {
        self.original.validate()?;
        if !crate::provider_finality::identifier(&self.operation_id)
            || !crate::provider_finality::identifier(&self.resource_version)
            || !crate::provider_finality::digest(&self.response_sha256)
        {
            return Err(AdapterError::Rejected(
                "home delete acknowledgement is invalid".into(),
            ));
        }
        Ok(())
    }
}

pub use cma_sandbox_contract::home_finality::HomeCleanupScope;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeFinalityReceipt {
    pub(crate) delete: HomeDeleteReceipt,
    pub(crate) claim_absence_observation_sha256: String,
    pub(crate) cleanup_scope: HomeCleanupScope,
}
impl HomeFinalityReceipt {
    pub fn original(&self) -> &HomeProvisionReceipt {
        self.delete.original()
    }
    pub fn delete_operation_id(&self) -> &str {
        self.delete.operation_id()
    }
    pub fn delete_receipt(&self) -> HomeDeleteReceipt {
        self.delete.clone()
    }
    pub fn validate(&self) -> Result<()> {
        self.delete.validate()?;
        if self.claim_absence_observation_sha256 != Self::absence_digest(&self.delete)? {
            return Err(AdapterError::Rejected(
                "home claim absence observation does not match its original acknowledgement".into(),
            ));
        }
        Ok(())
    }
    pub(crate) fn absence_digest(delete: &HomeDeleteReceipt) -> Result<String> {
        crate::provider_request_digest(&("cma.namespaced-home-claim-absence.v1", delete, 404_u16))
    }
}
