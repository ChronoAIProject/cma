//! Layer 3 ports for native VCT recovery and re-observation.

use crate::{
    native_vct_recovery::{self, NativeRecoveryError},
    native_vct_recovery_policy::MemberSpecError,
};

use super::{
    api_error, model, recovery::claim_fields, rejected, AgentSandboxPools, NativePoolClaim,
    NativePoolHomeOrigin, Result,
};
use cma_sandbox_contract::error::AdapterError;
use super::HomeVolumeAttachment;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::api::DynamicObject;

impl AgentSandboxPools {
    pub(super) async fn recover_native_vct(
        &self,
        original: &NativePoolClaim,
    ) -> Result<Option<HomeVolumeAttachment>> {
        let desired = self.native_recovery_claim(original)?;
        let claim = self
            .claims
            .get_opt(&original.name)
            .await
            .map_err(api_error)?;
        let Some(origin) = recovery_origin(original, &desired, claim)? else {
            return Ok(None);
        };
        let name = origin
            .claim
            .sandbox_name
            .as_deref()
            .ok_or_else(|| rejected("native Sandbox missing"))?;
        let (member, volume) = tokio::join!(self.members.get_opt(name), async {
            self.volumes
                .get_opt(&origin.storage_reference()?)
                .await
                .map_err(api_error)
        });
        self.recovered_native_attachment(&origin, member, volume)
    }

    /// Re-observe the exact recorded resource names while reading Claim authority.
    pub(super) async fn recover_known_native_vct(
        &self,
        recorded: &NativePoolHomeOrigin,
    ) -> Result<Option<HomeVolumeAttachment>> {
        let original = &recorded.claim;
        let desired = self.native_recovery_claim(original)?;
        let storage = recorded.storage_reference()?;
        let name = original
            .sandbox_name
            .as_deref()
            .ok_or_else(|| rejected("native Sandbox missing"))?;
        let (claim, member, volume) = tokio::join!(
            self.claims.get_opt(&original.name),
            self.members.get_opt(name),
            self.volumes.get_opt(&storage),
        );
        let Some(origin) = recovery_origin(original, &desired, claim.map_err(api_error)?)? else {
            return Ok(None);
        };
        if &origin != recorded {
            return Err(rejected(AdapterError::NATIVE_HOME_IDENTITY_REFUSAL));
        }
        self.recovered_native_attachment(&origin, member, volume.map_err(api_error))
    }

    pub(super) fn native_recovery_claim(
        &self,
        original: &NativePoolClaim,
    ) -> Result<DynamicObject> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        native_vct_recovery::native_recovery_claim(&original.name, &desired)
            .map_err(recovery_error)?;
        Ok(desired)
    }

    pub(super) fn recovered_native_attachment(
        &self,
        origin: &NativePoolHomeOrigin,
        member: std::result::Result<Option<DynamicObject>, kube::Error>,
        volume: Result<Option<PersistentVolumeClaim>>,
    ) -> Result<Option<HomeVolumeAttachment>> {
        native_vct_recovery::recovered_native_attachment(
            member,
            volume,
            |member| {
                self.member_owned(member, &origin.claim)?;
                Ok(self
                    .member_spec(member, origin, false)
                    .map_err(member_spec_error))
            },
            |volume| self.native_attachment(origin, volume),
            AdapterError::AdmittedSandboxSpecDrift,
        )
        .map_err(recovery_error)
    }
}

pub(super) fn recovery_origin(
    original: &NativePoolClaim,
    desired: &DynamicObject,
    claim: Option<DynamicObject>,
) -> Result<Option<NativePoolHomeOrigin>> {
    native_vct_recovery::recovery_origin(
        claim_fields(original),
        claim,
        |claim| super::claims::verify_claim(claim, desired),
        |origin: &NativePoolHomeOrigin| claim_fields(&origin.claim),
    )
    .map_err(recovery_error)
}

fn recovery_error(error: NativeRecoveryError<AdapterError>) -> AdapterError {
    match error {
        NativeRecoveryError::Provider(error) => api_error(error),
        NativeRecoveryError::Rejected(message) => rejected(message),
        NativeRecoveryError::Authority(error) => error,
    }
}

// formal: blocked — Keep the exact typed member-spec drift distinct from other Layer 3 errors. | Layer 3 AdapterError | The original Result keeps its success boolean and carries the same non-drift error. | member_spec_projection_keeps_every_raw_outcome
pub(super) fn member_spec_error(error: AdapterError) -> MemberSpecError<AdapterError> {
    match error {
        AdapterError::AdmittedSandboxSpecDrift => MemberSpecError::Drifted,
        error => MemberSpecError::Refused(error),
    }
}

#[cfg(test)]
#[test]
fn member_spec_projection_keeps_every_raw_outcome() {
    use crate::native_vct_recovery_policy::native_recovery_spec;

    let classify = |result: Result<bool>| native_recovery_spec(result.map_err(member_spec_error));
    assert!(matches!(classify(Ok(true)), Ok(Some(false))));
    assert!(matches!(classify(Ok(false)), Ok(None)));
    assert!(matches!(
        classify(Err(AdapterError::AdmittedSandboxSpecDrift)),
        Ok(Some(true))
    ));
    let reason = "fixture member spec refusal";
    assert!(matches!(
        classify(Err(rejected(reason))),
        Err(AdapterError::Rejected(message)) if message == reason
    ));
}
