//! Provider receipts bound to the runtime incarnation adopted before transport binding.

use cma_runtime_wire::home_volume::HomeVolumeScope;
use cma_runtime_wire::runtime::RuntimeHandle;
use cma_runtime_wire::runtime_failure::WireValueError;
use serde::{Deserialize, Serialize};

use super::identity::{same_provision_identity, ProvisionIdentity};
use super::validation::{check_finality, check_incarnation, check_provision};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeProviderIncarnation {
    scope: HomeVolumeScope,
    namespace: String,
    name: String,
    uid: String,
    generation: i64,
    binding_resource_version: String,
    identity_sha256: String,
}

impl RuntimeProviderIncarnation {
    // formal: no decision — Store every observed incarnation field unchanged.
    pub fn new(
        scope: HomeVolumeScope,
        namespace: String,
        name: String,
        uid: String,
        generation: i64,
        binding_resource_version: String,
        identity_sha256: String,
    ) -> Self {
        Self {
            scope,
            namespace,
            name,
            uid,
            generation,
            binding_resource_version,
            identity_sha256,
        }
    }

    // formal: no decision — Borrow the original provider scope.
    pub fn scope(&self) -> &HomeVolumeScope {
        &self.scope
    }

    // formal: no decision — Borrow the original namespace.
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    // formal: no decision — Borrow the original name.
    pub fn name(&self) -> &str {
        &self.name
    }

    // formal: no decision — Borrow the original UID.
    pub fn uid(&self) -> &str {
        &self.uid
    }

    // formal: no decision — Return the original provider generation.
    pub fn generation(&self) -> i64 {
        self.generation
    }

    // formal: no decision — Borrow the original provider identity digest.
    pub fn identity_sha256(&self) -> &str {
        &self.identity_sha256
    }

    // formal: no decision — Borrow the recorded binding resource version.
    pub fn binding_resource_version(&self) -> &str {
        &self.binding_resource_version
    }

    // formal: no decision — Replace only the version used for the binding identity comparison.
    pub fn set_binding_resource_version(&mut self, version: String) {
        self.binding_resource_version = version;
    }

    // formal: core — Check the original incarnation fields and preserve the exact rejection detail. | provider_finality::validation::check_incarnation
    pub fn validate(&self) -> Result<(), WireValueError> {
        self.validate_fields()
            .map_err(|detail| WireValueError::Rejected(detail.into()))
    }

    // formal: core — Pass the retained values to the receipt check. | provider_finality::validation::check_incarnation
    fn validate_fields(&self) -> Result<(), &'static str> {
        check_incarnation(
            self.scope.as_str(),
            &self.namespace,
            &self.name,
            &self.uid,
            self.generation,
            &self.binding_resource_version,
            &self.identity_sha256,
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeProvisionReceipt {
    operation_id: String,
    request_sha256: String,
    provider_response_sha256: String,
    handle: RuntimeHandle,
    incarnation: RuntimeProviderIncarnation,
    pre_dispatch_list_version: String,
}

impl RuntimeProvisionReceipt {
    // formal: no decision — Store every original provision receipt field unchanged.
    pub fn new(
        operation_id: String,
        request_sha256: String,
        provider_response_sha256: String,
        handle: RuntimeHandle,
        incarnation: RuntimeProviderIncarnation,
        pre_dispatch_list_version: String,
    ) -> Self {
        Self {
            operation_id,
            request_sha256,
            provider_response_sha256,
            handle,
            incarnation,
            pre_dispatch_list_version,
        }
    }

    // formal: no decision — Borrow the recorded runtime handle.
    pub fn handle(&self) -> &RuntimeHandle {
        &self.handle
    }

    // formal: no decision — Borrow the original operation identifier.
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }

    // formal: no decision — Borrow the recorded request digest.
    pub fn request_sha256(&self) -> &str {
        &self.request_sha256
    }

    // formal: no decision — Borrow the recorded provider response digest.
    pub fn provider_response_sha256(&self) -> &str {
        &self.provider_response_sha256
    }

    // formal: no decision — Borrow the original incarnation.
    pub fn incarnation(&self) -> &RuntimeProviderIncarnation {
        &self.incarnation
    }

    // formal: no decision — Borrow the list version observed before dispatch.
    pub fn pre_dispatch_list_version(&self) -> &str {
        &self.pre_dispatch_list_version
    }

    // formal: core — Compare the original and returned provision identities in full. | provider_finality::identity::same_provision_identity
    pub fn matches_original(&self, original: &Self) -> bool {
        same_provision_identity(original.identity(), self.identity())
    }

    // formal: no decision — Borrow the original receipt and incarnation fields unchanged.
    fn identity(&self) -> ProvisionIdentity<'_> {
        ProvisionIdentity {
            scope: self.incarnation.scope.as_str(),
            namespace: &self.incarnation.namespace,
            name: &self.incarnation.name,
            uid: &self.incarnation.uid,
            generation: self.incarnation.generation,
            binding_resource_version: &self.incarnation.binding_resource_version,
            identity_sha256: &self.incarnation.identity_sha256,
            operation_id: &self.operation_id,
            request_sha256: &self.request_sha256,
            provider_response_sha256: &self.provider_response_sha256,
            handle: self.handle.as_str(),
            pre_dispatch_list_version: &self.pre_dispatch_list_version,
        }
    }

    // formal: core — Pass the actual incarnation validation and original provision fields into the checked decision. | provider_finality::validation::check_provision
    pub fn validate(&self) -> Result<(), WireValueError> {
        self.validate_fields()
            .map_err(|detail| WireValueError::Rejected(detail.into()))
    }

    // formal: core — Pass the retained values to the receipt check. | provider_finality::validation::check_provision
    fn validate_fields(&self) -> Result<(), &'static str> {
        check_provision(
            self.incarnation.validate_fields(),
            &self.operation_id,
            &self.pre_dispatch_list_version,
            &self.request_sha256,
            &self.provider_response_sha256,
            &self.handle.0,
            (&self.incarnation.name, &self.incarnation.uid),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeFinalityReceipt {
    original: RuntimeProvisionReceipt,
    delete_operation_id: String,
    delete_resource_version: String,
    delete_response_sha256: String,
    absent_runtime_list_version: String,
    absent_owned_pods_list_version: String,
}

impl RuntimeFinalityReceipt {
    // formal: no decision — Store the original provision and fields observed through finality.
    pub fn new(
        original: RuntimeProvisionReceipt,
        delete_operation_id: String,
        delete_resource_version: String,
        delete_response_sha256: String,
        absent_runtime_list_version: String,
        absent_owned_pods_list_version: String,
    ) -> Self {
        Self {
            original,
            delete_operation_id,
            delete_resource_version,
            delete_response_sha256,
            absent_runtime_list_version,
            absent_owned_pods_list_version,
        }
    }

    // formal: no decision — Borrow the original provision receipt.
    pub fn original(&self) -> &RuntimeProvisionReceipt {
        &self.original
    }

    // formal: no decision — Borrow the recorded delete operation identifier.
    pub fn delete_operation_id(&self) -> &str {
        &self.delete_operation_id
    }

    // formal: no decision — Borrow the resource version used for deletion.
    pub fn delete_resource_version(&self) -> &str {
        &self.delete_resource_version
    }

    // formal: no decision — Borrow the original DELETE response digest.
    pub fn delete_response_sha256(&self) -> &str {
        &self.delete_response_sha256
    }

    // formal: no decision — Borrow the version that observed the original runtime absent.
    pub fn absent_runtime_list_version(&self) -> &str {
        &self.absent_runtime_list_version
    }

    // formal: no decision — Borrow the version that observed the original runtime's Pods absent.
    pub fn absent_owned_pods_list_version(&self) -> &str {
        &self.absent_owned_pods_list_version
    }

    // formal: core — Pass the actual provision validation and original finality fields into the checked decision. | provider_finality::validation::check_finality
    pub fn validate(&self) -> Result<(), WireValueError> {
        check_finality(
            self.original.validate_fields(),
            &self.delete_operation_id,
            &self.delete_resource_version,
            &self.delete_response_sha256,
            &self.absent_runtime_list_version,
            &self.absent_owned_pods_list_version,
        )
        .map_err(|detail| WireValueError::Rejected(detail.into()))
    }
}
