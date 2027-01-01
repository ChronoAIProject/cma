//! Layer 3 authority and port errors for native home proof.

pub(crate) use crate::native_home_proof::NativeHomeRevision;
use crate::native_home_proof::{self, NativeHomeProofError, NativeHomeRead};

use super::native_home_recovery::member_spec_error;
use super::{api_error, claims, model, rejected, unavailable, AgentSandboxPools, NativePoolClaim};
use cma_sandbox_contract::error::{AdapterError, Result};
use super::HomeVolumeAttachment;
use k8s_openapi::apimachinery::pkg::apis::meta::v1::Time;
use kube::api::DynamicObject;

impl AgentSandboxPools {
    // formal: blocked — Read the original Claim and keep only its live creation time. | Layer 3 Claim validation and provider read | Use the named, owned Claim before projecting its time. | agent_sandbox::pool::native_admission_read_tests::pre_bind_exit_two_exhausts_the_budget_on_the_third_start
    pub(in crate::agent_sandbox::native) async fn claim_creation_timestamp(
        &self,
        expected: &NativePoolClaim,
    ) -> Option<Time> {
        let (_, claim) = self.observe_claim_resource(expected).await.ok()?;
        native_home_proof::claim_creation_timestamp(claim)
    }

    // formal: blocked — Request the original full check without a reusable revision. | Layer 3 Home and named provider observations | Keep the result of the complete proof and carry its errors. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_reads_all_four_known_resources_in_one_round
    pub(crate) async fn prove_native_home(
        &self,
        home: &HomeVolumeAttachment,
    ) -> Result<DynamicObject> {
        self.prove_native_home_version(home, None)
            .await
            .map(|(member, _, _)| member)
    }

    // formal: blocked — Validate the persisted origin before starting exact Claim, Sandbox and PVC reads. | Layer 3 Home receipts and provider reads | Supply the exact origin, expected member and attachment checks to Adapter. | agent_sandbox::pool::backend_tests::assignment_cache::native_proof_tests::native_proof_context_shares_dispatch_reads_but_revalidates_after_each_reply
    pub(crate) async fn prove_native_home_version(
        &self,
        home: &HomeVolumeAttachment,
        prior: Option<&NativeHomeRevision>,
    ) -> Result<(DynamicObject, Option<NativeHomeRevision>, bool)> {
        home.validate_for(&home.request.sandbox_id)?;
        let origin = home
            .receipt
            .native_authority
            .as_deref()
            .ok_or_else(|| rejected("native home authority missing"))?;
        origin.validate_for(
            &self.config.namespace,
            &self.config.deployment,
            &home.request,
        )?;
        let member_name = origin
            .claim
            .sandbox_name
            .as_deref()
            .ok_or_else(|| rejected("native Sandbox identity missing"))?;
        let volume_name = origin.storage_reference()?;

        native_home_proof::prove_native_home_version(
            NativeHomeRead {
                claims: &self.claims,
                claim_name: &origin.claim.name,
                claim_uid: &origin.claim.uid,
                member_name,
                members: &self.members,
                volume_name: &volume_name,
                volumes: &self.volumes,
                origin,
                home,
            },
            prior,
            || model::claim_for_receipt(&self.config, &origin.claim),
            claims::verify_claim,
            |claim| Ok(claims::receipt(&origin.claim.request, claim)?.sandbox_name),
            |member| {
                self.member_owned(member, &origin.claim)?;
                Ok(self
                    .member_spec(member, origin, false)
                    .map_err(member_spec_error))
            },
            |volume| self.native_attachment(origin, volume),
        )
        .await
        .map_err(home_proof_error)
    }
}

// formal: blocked — Present native proof refusals through the existing port. | Kubernetes Error and existing Layer 3 error constructors | Keep provider and authority errors, unavailable and rejected text, and typed spec drift. | agent_sandbox::pool::native_proof::error_tests::home_proof_error_preserves_every_raw_variant
fn home_proof_error(error: NativeHomeProofError<AdapterError>) -> AdapterError {
    match error {
        NativeHomeProofError::Provider(error) => api_error(error),
        NativeHomeProofError::Unavailable(message) => unavailable(message),
        NativeHomeProofError::Rejected(message) => rejected(message),
        NativeHomeProofError::Authority(error) => error,
        NativeHomeProofError::Drifted => AdapterError::AdmittedSandboxSpecDrift,
    }
}

#[cfg(test)]
mod error_tests {
    use super::*;
    use serde_json::json;

    fn provider(mapping: impl Fn(kube::Error) -> AdapterError) {
        for (code, reason, expected) in [
            (
                429,
                "TooManyRequests",
                AdapterError::AtCapacity("Kubernetes API throttled the request".into()),
            ),
            (
                409,
                "Conflict",
                AdapterError::Unavailable(
                    "Kubernetes Sandbox resource changed; retry after revalidation".into(),
                ),
            ),
            (
                409,
                "AlreadyExists",
                AdapterError::Rejected("Kubernetes rejected Sandbox operation (409)".into()),
            ),
            (
                403,
                "Forbidden",
                AdapterError::Rejected("Kubernetes rejected Sandbox operation (403)".into()),
            ),
            (
                500,
                "InternalError",
                AdapterError::Unavailable("Kubernetes Sandbox operation failed".into()),
            ),
        ] {
            let response = serde_json::from_value(json!({
                "status":"Failure","message":"upstream fixture","reason":reason,"code":code,
            }))
            .unwrap();
            assert_eq!(
                mapping(kube::Error::Api(response)),
                expected,
                "{code} {reason}"
            );
        }
        assert_eq!(
            mapping(kube::Error::BuildRequest(
                kube::core::request::Error::Validation("fixture request".into())
            )),
            AdapterError::Unavailable("Kubernetes Sandbox operation failed".into()),
        );
    }

    #[test]
    fn home_proof_error_preserves_every_raw_variant() {
        provider(|error| home_proof_error(NativeHomeProofError::Provider(error)));
        let authority = AdapterError::StaleFence { current_fence: 42 };
        assert_eq!(
            home_proof_error(NativeHomeProofError::Authority(authority.clone())),
            authority
        );
        assert_eq!(
            home_proof_error(NativeHomeProofError::Unavailable(
                "fixture home unavailable"
            )),
            AdapterError::Unavailable("fixture home unavailable".into()),
        );
        assert_eq!(
            home_proof_error(NativeHomeProofError::Rejected("fixture home refusal")),
            AdapterError::Rejected("fixture home refusal".into()),
        );
        assert_eq!(
            home_proof_error(NativeHomeProofError::Drifted),
            AdapterError::AdmittedSandboxSpecDrift
        );
    }
}
