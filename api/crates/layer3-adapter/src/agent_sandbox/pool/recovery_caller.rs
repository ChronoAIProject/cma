//! Layer 3 binding for durable home recovery.

use cma_sandbox_adapter::native_claim_home_recovery::{self, ClaimFields, HomeRecoveryError};
use kube::ResourceExt;

use super::{
    model, rejected, AgentSandboxPools, NativePoolClaim, NativePoolClaimRequest,
    NativePoolHomeOrigin, Result,
};
use crate::{provider::PersistentHomeVolumes, HomeVolumeAttachment};

impl AgentSandboxPools {
    /// Read-only recovery against durable claim authority. This remains possible
    /// after the claim and seed are deleted; it never adopts another claim's disk
    /// and is not proof that the original member/Pod has stopped using the home.
    // formal: blocked — Bind the original native and legacy Home recovery callbacks. | Layer 3 typed request, provider reads and decoded receipts | Preserve the stored Claim identity before either route. | native_home_recovery::recovery_matches_the_persisted_origin
    pub async fn recover_home(
        &self,
        original: &NativePoolClaim,
    ) -> Result<Option<HomeVolumeAttachment>> {
        if original.request.home.policy.is_native_vct() {
            return self.recover_native_vct(original).await;
        }
        let desired = model::claim_for_receipt(&self.config, original)?;
        native_claim_home_recovery::recover_legacy_home(
            claim_fields(original),
            &desired.name_any(),
            PersistentHomeVolumes::recover_native_claim(
                &self.volumes,
                &self.config.namespace,
                &self.config.deployment,
                &original.request.home,
            ),
            |origin: &NativePoolHomeOrigin| claim_fields(&origin.claim),
            |volume| {
                let receipt = PersistentHomeVolumes::native_home_receipt(
                    &self.config.namespace,
                    &self.config.deployment,
                    &original.request.home,
                    volume,
                )?;
                Ok(HomeVolumeAttachment {
                    request: original.request.home.clone(),
                    receipt,
                })
            },
        )
        .await
        .map_err(|error| match error {
            HomeRecoveryError::Rejected(message) => rejected(message),
            HomeRecoveryError::Authority(error) => error,
        })
    }
}

// formal: no decision — Borrow the four original Claim fields.
pub(super) fn claim_fields(claim: &NativePoolClaim) -> ClaimFields<'_, NativePoolClaimRequest> {
    ClaimFields {
        request: &claim.request,
        name: &claim.name,
        uid: &claim.uid,
        member: claim.sandbox_name.as_deref(),
    }
}
