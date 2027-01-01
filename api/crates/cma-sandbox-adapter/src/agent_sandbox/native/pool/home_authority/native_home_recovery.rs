//! Native VCT recovery and re-observation through the provider APIs.

use crate::{
    native_vct_recovery::{self, NativeRecoveryError},
    native_vct_recovery_policy::{known_native_home_origin, MemberSpecError},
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
    // formal: blocked — Recover a published Home only after the live original Claim resolves. | Kubernetes named reads and typed origin | Read no members or PVCs before the verified Claim; retain precedence of the member reply. | agent_sandbox::native::pool::native_home_tests::read_tests::native_home_recovery_never_reads_dependents_after_invalid_claim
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
    // formal: blocked — Compare the entire recorded origin to the fresh Claim before consuming its dependents. | Kubernetes concurrent reads and retained Home equality | Preserve absence and refuse a changed origin even when both dependent reads succeed. | agent_sandbox::native::pool::native_home_tests::read_tests::known_home_distinguishes_absence_from_changed_origin_before_dependents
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
        let observed = recovery_origin(original, &desired, claim.map_err(api_error)?)?;
        let Some(origin) = known_native_home_origin(observed.map(|origin| {
            let matches = &origin == recorded;
            (origin, matches)
        }))
        .map_err(|()| rejected(AdapterError::NATIVE_HOME_IDENTITY_REFUSAL))? else {
            return Ok(None);
        };
        self.recovered_native_attachment(&origin, member, volume.map_err(api_error))
    }

    // formal: blocked — Render the original receipt and verify its expected Claim name before the read. | Kubernetes resource construction and typed error conversion | Keep the original receipt validation ahead of the named provider read. | agent_sandbox::native::pool::native_home_tests::read_tests::native_home_recovery_never_reads_dependents_after_invalid_claim
    pub(super) fn native_recovery_claim(
        &self,
        original: &NativePoolClaim,
    ) -> Result<DynamicObject> {
        let desired = model::claim_for_receipt(&self.config, original)?;
        native_vct_recovery::native_recovery_claim(&original.name, &desired)
            .map_err(recovery_error)?;
        Ok(desired)
    }

    // formal: blocked — Supply the original member and volume results to the typed Home verifier. | Kubernetes member and PVC metadata | Preserve ownership before spec and carry the same attachment and drift error. | agent_sandbox::native::pool::native_home_tests::read_tests::native_home_recovery_preserves_member_result_before_faster_pvc_failure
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

// formal: blocked — Present the original Claim fields and observed provider object to the recovery verifier. | Kubernetes object and Serde JSON | Keep the exact request, UID and assignment evidence and error category. | agent_sandbox::native::pool::native_home_tests::read_tests::native_home_verification_keeps_recovery_absence_and_authority_errors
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

// formal: blocked — Convert the original provider, local refusal and authority results. | Kube error and Contract AdapterError | Preserve all three raw variants and their original payloads. | agent_sandbox::native::pool::native_home_recovery::recovery_error_preserves_provider_and_authority_payloads
fn recovery_error(error: NativeRecoveryError<AdapterError>) -> AdapterError {
    match error {
        NativeRecoveryError::Provider(error) => api_error(error),
        NativeRecoveryError::Rejected(message) => rejected(message),
        NativeRecoveryError::Authority(error) => error,
    }
}

// formal: blocked — Keep the exact typed member-spec drift distinct from other provider errors. | Contract AdapterError | The original Result keeps its success boolean and carries the same non-drift error. | agent_sandbox::native::pool::native_home_recovery::member_spec_projection_keeps_every_raw_outcome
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

#[cfg(test)]
#[test]
fn recovery_error_preserves_provider_and_authority_payloads() {
    let provider = kube::Error::Api(serde_json::from_value(serde_json::json!({
        "status": "Failure", "code": 403, "reason": "Forbidden", "message": "fixture"
    })).unwrap());
    assert!(matches!(
        recovery_error(NativeRecoveryError::Provider(provider)),
        AdapterError::Rejected(detail) if detail == "Kubernetes rejected Sandbox operation (403)"
    ));
    assert!(matches!(
        recovery_error(NativeRecoveryError::Rejected("original refusal")),
        AdapterError::Rejected(detail) if detail == "original refusal"
    ));
    assert!(matches!(
        recovery_error(NativeRecoveryError::Authority(AdapterError::Unavailable("pending".into()))),
        AdapterError::Unavailable(detail) if detail == "pending"
    ));
}
