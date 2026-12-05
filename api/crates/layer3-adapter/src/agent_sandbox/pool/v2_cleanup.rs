//! Confirms provider objects are gone after an aborted warm-pool claim without LIST calls.
use kube::api::{DeleteParams, DynamicObject, Preconditions, PropagationPolicy};
use kube::ResourceExt;

use super::v2_claim::AbortedClaimAbsence;
use super::{api_error, model, rejected, unavailable, AgentSandboxPools, Result, OWNER_LABEL};
use crate::AdapterError;

impl AgentSandboxPools {
    /// Refuse to retire an object this deployment does not own, or one whose
    /// UID differs from the recorded binding.
    pub(super) fn verify_retirement_ownership(
        &self,
        obj: &DynamicObject,
        expected_uid: Option<&str>,
    ) -> Result<()> {
        if obj.namespace().as_deref() != Some(&self.config.namespace)
            || obj.labels().get(OWNER_LABEL) != Some(&self.config.deployment)
        {
            return Err(rejected(
                "warm pool retirement refused: object not owned by this deployment",
            ));
        }
        if let Some(uid) = expected_uid {
            if obj.uid().as_deref() != Some(uid) {
                return Err(AdapterError::NativePoolBindingUidMismatch);
            }
        }
        Ok(())
    }

    /// Confirms provider objects are gone after a failed or aborted claim without LIST calls.
    ///
    /// Issues `Foreground` DELETE with UID+RV preconditions and returns `ConfirmedAbsent` ONLY
    /// once `SandboxClaim` (and any supplied `last_known_sandbox_name` member/PVC) are 404.
    pub async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        last_known_sandbox_name: Option<&str>,
    ) -> Result<AbortedClaimAbsence> {
        if !super::super::model::dns_label(claim_name)
            || !crate::provider_finality::digest(expected_claim_key)
        {
            return Err(rejected("invalid aborted claim cleanup parameters"));
        }
        if let Some(claim) = self.claims.get_opt(claim_name).await.map_err(api_error)? {
            if claim.namespace().as_deref() != Some(&self.config.namespace)
                || claim.labels().get(OWNER_LABEL) != Some(&self.config.deployment)
                || claim
                    .annotations()
                    .get(model::CLAIM_KEY_ANNOTATION)
                    .map(String::as_str)
                    != Some(expected_claim_key)
            {
                return Err(rejected(
                    "aborted claim cleanup refused: foreign or mismatched claim key",
                ));
            }
            if claim.metadata.deletion_timestamp.is_none() {
                let params = foreground_delete_params(&claim)?;
                match self.claims.delete(claim_name, &params).await {
                    Ok(_) => return Ok(AbortedClaimAbsence::StillTerminating),
                    Err(kube::Error::Api(err)) if err.code == 404 => {}
                    Err(kube::Error::Api(err)) if err.code == 412 => {
                        return Err(unavailable(
                            "Kubernetes precondition failed deleting aborted claim; retry",
                        ));
                    }
                    Err(err) => return Err(api_error(err)),
                }
            } else {
                return Ok(AbortedClaimAbsence::StillTerminating);
            }
        }

        if let Some(sbx) = last_known_sandbox_name.filter(|s| !s.is_empty()) {
            if !super::super::model::dns_label(sbx) {
                return Err(rejected(
                    "invalid last_known_sandbox_name for claim cleanup",
                ));
            }
            let volume_name = format!("home-{sbx}");
            let (member_res, volume_res) = tokio::join!(
                self.members.get_opt(sbx),
                self.volumes.get_opt(&volume_name)
            );
            if let Some(member) = member_res.map_err(api_error)? {
                let owned_by_claim = member
                    .metadata
                    .owner_references
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|o| {
                        o.api_version == super::API_VERSION
                            && o.kind == "SandboxClaim"
                            && o.name == claim_name
                    });
                if owned_by_claim {
                    if member.metadata.deletion_timestamp.is_none() {
                        let params = foreground_delete_params(&member)?;
                        match self.members.delete(sbx, &params).await {
                            Ok(_) => return Ok(AbortedClaimAbsence::StillTerminating),
                            Err(kube::Error::Api(err)) if err.code == 404 => {}
                            Err(kube::Error::Api(err)) if err.code == 412 => {
                                return Err(unavailable(
                                    "Kubernetes precondition failed deleting aborted Sandbox",
                                ));
                            }
                            Err(err) => return Err(api_error(err)),
                        }
                    } else {
                        return Ok(AbortedClaimAbsence::StillTerminating);
                    }
                }
            }
            if let Some(volume) = volume_res.map_err(api_error)? {
                let owned_by_sbx = volume
                    .metadata
                    .owner_references
                    .as_deref()
                    .unwrap_or_default()
                    .iter()
                    .any(|o| {
                        o.api_version == "agents.x-k8s.io/v1beta1"
                            && o.kind == "Sandbox"
                            && o.name == sbx
                    });
                if owned_by_sbx {
                    return Ok(AbortedClaimAbsence::StillTerminating);
                }
            }
        }

        Ok(AbortedClaimAbsence::ConfirmedAbsent)
    }
}

pub(super) fn foreground_delete_params(obj: &DynamicObject) -> Result<DeleteParams> {
    let uid = obj
        .uid()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| rejected("Kubernetes object UID missing for fenced delete"))?;
    let resource_version = obj
        .resource_version()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| rejected("Kubernetes object resourceVersion missing for fenced delete"))?;
    Ok(DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..DeleteParams::default()
    })
}
