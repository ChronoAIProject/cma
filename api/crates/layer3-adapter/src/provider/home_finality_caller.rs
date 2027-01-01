use super::*;
use crate::{HomeCleanupScope, HomeDeleteReceipt, HomeFinalityReceipt, HomeProvisionReceipt};
use cma_sandbox_adapter::{
    home_delete_policy::{home_claim_absence, home_delete_authority, home_finality_scope, HomeClaimFields},
    home_finality_receipts::{delete_original_home_claim, HomeDeleteRequestError},
};

impl PersistentHomeVolumes {
    // formal: blocked — Require the original scope and operation before reading the observed PVC for its deletion fence. | Kubernetes PVC and Sandbox Adapter home_delete_authority | Keep the actual operation and scope checked before any provider request. | provider::home_volumes::original_claim::tests::original_home_delete_refuses_foreign_scope_or_invalid_operation_before_io
    pub(super) async fn delete_home_acknowledged(
        &self,
        original: &HomeProvisionReceipt,
        operation_id: &str,
    ) -> Result<HomeDeleteReceipt> {
        original.validate()?;
        if !home_delete_authority(
            original.provider_scope().as_str(),
            self.provider.scope().as_str(),
            operation_id,
        ) {
            return Err(invalid());
        }
        let home = original.home();
        let claim = self.read(&home.request).await?.ok_or_else(invalid)?;
        let observed = self.receipt(&home.request, &claim)?;
        let acknowledgement = delete_original_home_claim(
            self.provider.claims(),
            fields(&home.receipt),
            fields(&observed),
            &claim,
        )
        .await
        .map_err(|error| match error {
            HomeDeleteRequestError::Ineligible => invalid(),
            HomeDeleteRequestError::Kubernetes(error) => {
                failure("delete exact original home claim", error)
            }
            HomeDeleteRequestError::Digest(error) => error.into(),
        })?;
        let receipt = HomeDeleteReceipt {
            original: original.clone(),
            operation_id: operation_id.to_owned(),
            resource_version: acknowledgement.resource_version,
            response_sha256: acknowledgement.response_sha256,
        };
        receipt.validate()?;
        Ok(receipt)
    }

    // formal: blocked — Grant finality only after the subsequent scoped GET observes absence. | Kubernetes PVC and Sandbox Adapter home_claim_absence | Grant finality only from confirmed absence after the exact scoped read. | provider::home_volumes::original_claim::tests::original_home_delete_ack_and_claim_absence_use_only_namespaced_pvc_authority
    pub(super) async fn observe_home_claim_absence(
        &self,
        delete: &HomeDeleteReceipt,
    ) -> Result<HomeFinalityReceipt> {
        delete.validate()?;
        if !home_finality_scope(
            delete.original.provider_scope().as_str(),
            self.provider.scope().as_str(),
        ) {
            return Err(invalid());
        }
        let home = delete.original.home();
        // Existing or rebound names remain held. An authorized namespaced GET
        // must observe absence after the persisted original delete acknowledgement.
        if !home_claim_absence(self.read(&home.request).await)? {
            return Err(AdapterError::Unavailable(
                "original home claim deletion is pending".into(),
            ));
        }
        let receipt = HomeFinalityReceipt {
            delete: delete.clone(),
            claim_absence_observation_sha256: HomeFinalityReceipt::absence_digest(delete)?,
            cleanup_scope: HomeCleanupScope::NamespacedClaim,
        };
        receipt.validate()?;
        Ok(receipt)
    }
}

// formal: no decision — Project all physical identity fields and native authority presence.
fn fields(receipt: &HomeVolumeReceipt) -> HomeClaimFields<'_> {
    HomeClaimFields {
        volume_id: &receipt.volume_id,
        request_digest: &receipt.request_sha256,
        reference: &receipt.storage_reference,
        generation: &receipt.storage_generation,
        native: receipt.native_authority.is_some(),
    }
}

// formal: no decision — Construct the original identity refusal.
fn invalid() -> AdapterError {
    AdapterError::Rejected("original home deletion identity is unavailable or changed".into())
}
