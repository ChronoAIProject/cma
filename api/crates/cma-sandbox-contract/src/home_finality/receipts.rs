//! Acknowledged creation, exact deletion and observed claim absence for a Home.

use cma_runtime_wire::{
    home_volume::{HomeVolumeRequest, HomeVolumeScope},
    provider_finality::provider_request_digest,
    runtime_failure::WireValueError,
};
use serde::{Deserialize, Serialize};

use crate::home_volume::{HomeVolumeAttachment, HomeVolumeAuthority};

use super::{
    validation::{
        check_home_absence, check_home_delete, check_home_provision, matches_home_original,
    },
    HomeCleanupScope,
};

/// The actual successful original PVC POST response. A later GET cannot create it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeProvisionReceipt<A> {
    provider_scope: HomeVolumeScope,
    home: HomeVolumeAttachment<A>,
    operation_id: String,
    creation_resource_version: String,
    creation_response_sha256: String,
}

impl<A> HomeProvisionReceipt<A> {
    // formal: no decision — Store the original provider scope, attachment and acknowledgement.
    pub fn new(
        provider_scope: HomeVolumeScope,
        home: HomeVolumeAttachment<A>,
        operation_id: String,
        creation_resource_version: String,
        creation_response_sha256: String,
    ) -> Self {
        Self {
            provider_scope,
            home,
            operation_id,
            creation_resource_version,
            creation_response_sha256,
        }
    }

    // formal: no decision — Borrow the original provider scope.
    pub fn provider_scope(&self) -> &HomeVolumeScope {
        &self.provider_scope
    }

    // formal: no decision — Borrow the original Home attachment.
    pub fn home(&self) -> &HomeVolumeAttachment<A> {
        &self.home
    }

    // formal: no decision — Borrow the original creation operation identifier.
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }

    // formal: no decision — Borrow the resource version from the original PVC POST.
    pub fn creation_resource_version(&self) -> &str {
        &self.creation_resource_version
    }
}

impl<A: HomeVolumeAuthority<Error: From<WireValueError>>> HomeProvisionReceipt<A> {
    // formal: core — Match the exact original request, operation, scope and ownership after the receipt check. | Attachment validation | Compare the actual retained and requested HomeVolumeRequest values. | home_finality::validation::matches_home_original
    pub fn matches_original(&self, request: &HomeVolumeRequest, operation: &str) -> bool {
        matches_home_original(
            self.validate().is_ok(),
            &self.operation_id,
            operation,
            self.home.receipt.native_authority.is_some(),
            request.scope.as_ref().map(HomeVolumeScope::as_str),
            self.provider_scope.as_str(),
            || &self.home.request == request,
        )
    }

    // formal: core — Keep the original scope and attachment refusals before checking creation evidence. | Attachment validation | Pass the recorded scope, attachment scope and exact acknowledgement fields. | home_finality::validation::check_home_provision
    pub fn validate(&self) -> Result<(), A::Error> {
        self.provider_scope.validate()?;
        let request = &self.home.request;
        self.home.validate_for(&request.sandbox_id)?;
        check_home_provision(
            self.provider_scope.as_str(),
            request.scope.as_ref().map(HomeVolumeScope::as_str),
            &self.operation_id,
            &self.creation_resource_version,
            &self.creation_response_sha256,
        )
        .map_err(rejected)
    }
}

/// Persisted after an acknowledged DELETE fenced by the original PVC UID and current RV.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeDeleteReceipt<A> {
    original: HomeProvisionReceipt<A>,
    operation_id: String,
    resource_version: String,
    response_sha256: String,
}

impl<A> HomeDeleteReceipt<A> {
    // formal: no decision — Store the original provision and exact Delete acknowledgement.
    pub fn new(
        original: HomeProvisionReceipt<A>,
        operation_id: String,
        resource_version: String,
        response_sha256: String,
    ) -> Self {
        Self {
            original,
            operation_id,
            resource_version,
            response_sha256,
        }
    }

    // formal: no decision — Borrow the original creation receipt.
    pub fn original(&self) -> &HomeProvisionReceipt<A> {
        &self.original
    }

    // formal: no decision — Borrow the original Delete operation identifier.
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
}

impl<A: HomeVolumeAuthority<Error: From<WireValueError>>> HomeDeleteReceipt<A> {
    // formal: core — Keep the original provision refusal before checking the Delete acknowledgement. | home_finality::validation::check_home_delete
    pub fn validate(&self) -> Result<(), A::Error> {
        self.original.validate()?;
        check_home_delete(
            &self.operation_id,
            &self.resource_version,
            &self.response_sha256,
        )
        .map_err(rejected)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HomeFinalityReceipt<A> {
    delete: HomeDeleteReceipt<A>,
    claim_absence_observation_sha256: String,
    cleanup_scope: HomeCleanupScope,
}

impl<A> HomeFinalityReceipt<A> {
    // formal: no decision — Store the exact Delete acknowledgement, absence observation and cleanup scope.
    pub fn new(
        delete: HomeDeleteReceipt<A>,
        claim_absence_observation_sha256: String,
        cleanup_scope: HomeCleanupScope,
    ) -> Self {
        Self {
            delete,
            claim_absence_observation_sha256,
            cleanup_scope,
        }
    }

    // formal: no decision — Borrow the original provision through the Delete acknowledgement.
    pub fn original(&self) -> &HomeProvisionReceipt<A> {
        self.delete.original()
    }

    // formal: no decision — Borrow the original Delete operation identifier.
    pub fn delete_operation_id(&self) -> &str {
        self.delete.operation_id()
    }

    // formal: no decision — Borrow the exact Delete acknowledgement carried by the finality receipt.
    pub fn acknowledged_delete(&self) -> &HomeDeleteReceipt<A> {
        &self.delete
    }

    // formal: no decision — Read the retained cleanup scope.
    pub fn cleanup_scope(&self) -> HomeCleanupScope {
        self.cleanup_scope
    }
}

impl<A: Clone> HomeFinalityReceipt<A> {
    // formal: no decision — Clone the same complete Delete acknowledgement.
    pub fn delete_receipt(&self) -> HomeDeleteReceipt<A> {
        self.delete.clone()
    }
}

impl<A: HomeVolumeAuthority<Error: From<WireValueError>> + Serialize> HomeFinalityReceipt<A> {
    // formal: core — Retain the original Delete refusal before checking the exact absence observation. | Provider digest | Compare the original receipt field to the existing digest of the exact Delete acknowledgement. | home_finality::validation::check_home_absence
    pub fn validate(&self) -> Result<(), A::Error> {
        self.delete.validate()?;
        let expected = Self::absence_digest(&self.delete)?;
        check_home_absence(&self.claim_absence_observation_sha256, &expected).map_err(rejected)
    }

    // formal: no decision — Hash the same original acknowledgement and namespaced Claim absence coordinates.
    pub fn absence_digest(delete: &HomeDeleteReceipt<A>) -> Result<String, A::Error> {
        provider_request_digest(&("cma.namespaced-home-claim-absence.v1", delete, 404_u16))
            .map_err(Into::into)
    }
}

// formal: no decision — Preserve the exact diagnostic through the existing Wire error conversion.
fn rejected<E: From<WireValueError>>(detail: &'static str) -> E {
    WireValueError::Rejected(detail.into()).into()
}
