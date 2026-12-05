//! Confirms provider objects are gone after an aborted warm-pool claim, using direct GETs
//! with a Claim-UID member lookup fallback when status.sandbox.name is not yet published.
//!
//! Checkpoints Claim UID, assigned Sandbox name/UID, and PVC UID BEFORE issuing
//! any Foreground DELETE, validates every ownerReference UID before deleting or
//! certifying absence, and requires absence of Claim, original Sandbox, Pod, and PVC.
use kube::api::{DeleteParams, DynamicObject, ListParams, Preconditions, PropagationPolicy};
use kube::ResourceExt;

use super::v2_claim::{AbortedClaimAbsence, AbortedClaimCheckpoint};
use super::{
    api_error, model, rejected, unavailable, AgentSandboxPools, Result, DIGEST_ANNOTATION,
    OWNER_LABEL,
};
use crate::AdapterError;

const SANDBOX_API_VERSION: &str = "agents.x-k8s.io/v1beta1";

impl AgentSandboxPools {
    /// Confirm the live definition matches the recorded retirement identity.
    pub(super) fn verify_retirement_ownership(
        &self,
        obj: &DynamicObject,
        expected_uid: Option<&str>,
        expected_kind: &str,
        config_sha256: &str,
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
        if obj.types.as_ref().map(|types| types.kind.as_str()) != Some(expected_kind)
            || obj.annotations().get(DIGEST_ANNOTATION).map(String::as_str) != Some(config_sha256)
        {
            return Err(rejected(
                "warm pool retirement refused: definition kind or config digest does not match",
            ));
        }
        Ok(())
    }

    /// Checkpoint Claim/descendant identities before DELETE and prove physical
    /// absence of Claim, original Sandbox, Pod, and PVC without LIST calls.
    pub async fn delete_aborted_claim_and_confirm_absent(
        &self,
        claim_name: &str,
        expected_claim_key: &str,
        recorded: &AbortedClaimCheckpoint,
    ) -> Result<AbortedClaimAbsence> {
        if !super::super::model::dns_label(claim_name)
            || !crate::provider_finality::digest(expected_claim_key)
        {
            return Err(rejected("invalid aborted claim cleanup parameters"));
        }
        if let Some(name) = recorded.sandbox_name.as_deref() {
            if !super::super::model::dns_label(name) {
                return Err(rejected("invalid sandbox_name in aborted claim checkpoint"));
            }
        }
        let mut next = recorded.clone();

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
            let claim_uid = require_uid(&claim, "SandboxClaim")?;
            merge_uid(&mut next.claim_uid, &claim_uid, "SandboxClaim")?;
            let observed_sbx = claim
                .data
                .pointer("/status/sandbox/name")
                .and_then(|v| v.as_str())
                .filter(|v| !v.is_empty());
            if let Some(sbx) = observed_sbx {
                if !super::super::model::dns_label(sbx) {
                    return Err(rejected("invalid assigned Sandbox name on aborted Claim"));
                }
                if next.sandbox_name.as_deref().is_some_and(|exp| exp != sbx) {
                    return Err(rejected(
                        "aborted claim cleanup refused: assigned Sandbox name changed",
                    ));
                }
                next.sandbox_name = Some(sbx.to_owned());
            }
            if let Some(sbx) = next.sandbox_name.clone() {
                self.observe_descendants_for_checkpoint(claim_name, &claim_uid, &sbx, &mut next)
                    .await?;
            } else {
                // Before status.sandbox.name is published, discover any cold or warm
                // member owned by this exact Claim UID and checkpoint it BEFORE DELETE.
                self.discover_member_by_claim_uid(claim_name, &claim_uid, &mut next)
                    .await?;
            }
            // Persist newly discovered Claim/descendant identities BEFORE issuing DELETE.
            if &next != recorded {
                return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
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

        // If Claim vanished before status.sandbox.name was published, check by Claim UID
        // for any warm member owned by that exact Claim before falling back to claim_name.
        if next.sandbox_name.is_none() {
            if let Some(claim_uid) = next.claim_uid.clone() {
                self.discover_member_by_claim_uid(claim_name, &claim_uid, &mut next)
                    .await?;
                if &next != recorded {
                    return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                }
            }
        }

        let target_sbx = next
            .sandbox_name
            .clone()
            .unwrap_or_else(|| claim_name.to_owned());
        let target_sbx = target_sbx.as_str();
        if !super::super::model::dns_label(target_sbx) {
            return Err(rejected("invalid target Sandbox name for claim cleanup"));
        }
        let volume_name = format!("home-{target_sbx}");
        let (member_res, pod_res, volume_res) = tokio::join!(
            self.members.get_opt(target_sbx),
            self.pods.get_opt(target_sbx),
            self.volumes.get_opt(&volume_name)
        );
        let member = member_res.map_err(api_error)?;
        let pod = pod_res.map_err(api_error)?;
        let volume = volume_res.map_err(api_error)?;

        let mut active_member_uid = next.sandbox_uid.clone();
        if let Some(member) = member {
            let member_uid = require_uid(&member, "Sandbox")?;
            let owner_uid = owner_ref_uid(&member, super::API_VERSION, "SandboxClaim", claim_name);
            let uid_matched = next.sandbox_uid.as_deref() == Some(member_uid.as_str());
            let owner_matched = owner_uid.is_some_and(|uid| {
                next.claim_uid
                    .as_deref()
                    .is_none_or(|expected| expected == uid)
                    && next
                        .sandbox_uid
                        .as_deref()
                        .is_none_or(|expected| expected == member_uid)
            });
            if uid_matched || owner_matched {
                if let Some(uid) = owner_uid {
                    merge_uid(&mut next.claim_uid, uid, "SandboxClaim")?;
                }
                if next.sandbox_name.is_none() {
                    next.sandbox_name = Some(target_sbx.to_owned());
                }
                if next.sandbox_uid.is_none() {
                    next.sandbox_uid = Some(member_uid.clone());
                }
                active_member_uid = Some(member_uid.clone());
                if let Some(vol) = volume.as_ref() {
                    let pvc_uid = require_uid_pvc(vol)?;
                    let pvc_owned = owner_ref_uid_pvc(vol, SANDBOX_API_VERSION, "Sandbox", target_sbx)
                        == Some(member_uid.as_str());
                    if pvc_owned || next.pvc_uid.as_deref() == Some(pvc_uid.as_str()) {
                        merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
                    }
                }
                if &next != recorded {
                    return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                }
                if member.metadata.deletion_timestamp.is_none() {
                    let params = foreground_delete_params(&member)?;
                    match self.members.delete(target_sbx, &params).await {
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

        if let Some(pod) = pod {
            if let Some(owner_uid) = owner_ref_uid(&pod, SANDBOX_API_VERSION, "Sandbox", target_sbx) {
                let matches = match active_member_uid.as_deref() {
                    Some(expected) => expected == owner_uid,
                    None => pod.labels().get(OWNER_LABEL) == Some(&self.config.deployment),
                };
                if matches {
                    if next.sandbox_name.is_none() {
                        next.sandbox_name = Some(target_sbx.to_owned());
                    }
                    if next.sandbox_uid.is_none() {
                        next.sandbox_uid = Some(owner_uid.to_owned());
                        return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                    }
                    if pod.metadata.deletion_timestamp.is_none() {
                        let params = foreground_delete_params(&pod)?;
                        match self.pods.delete(target_sbx, &params).await {
                            Ok(_) => return Ok(AbortedClaimAbsence::StillTerminating),
                            Err(kube::Error::Api(err)) if err.code == 404 => {}
                            Err(kube::Error::Api(err)) if err.code == 412 => {
                                return Err(unavailable(
                                    "Kubernetes precondition failed deleting aborted Pod",
                                ));
                            }
                            Err(err) => return Err(api_error(err)),
                        }
                    } else {
                        return Ok(AbortedClaimAbsence::StillTerminating);
                    }
                }
            }
        }

        if let Some(volume) = volume {
            let vol_uid = require_uid_pvc(&volume)?;
            let uid_matched = next.pvc_uid.as_deref() == Some(vol_uid.as_str());
            let owner_uid = owner_ref_uid_pvc(&volume, SANDBOX_API_VERSION, "Sandbox", target_sbx);
            let owner_matched = owner_uid.is_some_and(|uid| {
                let member_matches = match active_member_uid.as_deref() {
                    Some(expected) => expected == uid,
                    None => next.claim_uid.is_some(),
                };
                let pvc_matches = next
                    .pvc_uid
                    .as_deref()
                    .is_none_or(|expected| expected == vol_uid);
                member_matches && pvc_matches
            });
            if uid_matched || owner_matched {
                if let Some(uid) = owner_uid {
                    if next.sandbox_uid.is_none() {
                        next.sandbox_uid = Some(uid.to_owned());
                    }
                }
                if next.pvc_uid.is_none() {
                    next.pvc_uid = Some(vol_uid);
                }
                if &next != recorded {
                    return Ok(AbortedClaimAbsence::NeedsCheckpoint(next));
                }
                // If ownerReference was stripped (e.g. partial detach before abort),
                // GC will not collect the PVC on its own: issue fenced DELETE by UID.
                if owner_uid.is_none() && volume.metadata.deletion_timestamp.is_none() {
                    let params = foreground_delete_params_pvc(&volume)?;
                    match self.volumes.delete(&volume_name, &params).await {
                        Ok(_) => return Ok(AbortedClaimAbsence::StillTerminating),
                        Err(kube::Error::Api(err)) if err.code == 404 => {}
                        Err(kube::Error::Api(err)) if err.code == 412 => {
                            return Err(unavailable(
                                "Kubernetes precondition failed deleting aborted PVC",
                            ));
                        }
                        Err(err) => return Err(api_error(err)),
                    }
                } else {
                    return Ok(AbortedClaimAbsence::StillTerminating);
                }
            }
        }

        Ok(AbortedClaimAbsence::ConfirmedAbsent {
            observed_claim_uid: next.claim_uid,
        })
    }

    async fn discover_member_by_claim_uid(
        &self,
        claim_name: &str,
        claim_uid: &str,
        next: &mut AbortedClaimCheckpoint,
    ) -> Result<()> {
        // Fast path: check direct cold member name first without any LIST call.
        if let Some(member) = self.members.get_opt(claim_name).await.map_err(api_error)? {
            if owner_ref_uid(&member, super::API_VERSION, "SandboxClaim", claim_name)
                == Some(claim_uid)
            {
                next.sandbox_name = Some(claim_name.to_owned());
                return self
                    .observe_descendants_for_checkpoint(claim_name, claim_uid, claim_name, next)
                    .await;
            }
        }
        // Fallback ONLY when status.sandbox.name was never published: find any warm
        // member owned by this exact Claim UID so it is checkpointed before DELETE.
        let listed = self
            .members
            .list(&ListParams::default())
            .await
            .map_err(api_error)?;
        let mut matched: Option<String> = None;
        for item in listed.items {
            if owner_ref_uid(&item, super::API_VERSION, "SandboxClaim", claim_name)
                == Some(claim_uid)
            {
                let name = item.name_any();
                if !super::super::model::dns_label(&name) {
                    return Err(rejected("invalid warm member Sandbox name on aborted Claim"));
                }
                if matched.replace(name).is_some() {
                    return Err(rejected(
                        "multiple Sandbox members owned by the same aborted Claim UID",
                    ));
                }
            }
        }
        if let Some(sbx) = matched {
            next.sandbox_name = Some(sbx.clone());
            self.observe_descendants_for_checkpoint(claim_name, claim_uid, &sbx, next)
                .await?;
        }
        Ok(())
    }

    async fn observe_descendants_for_checkpoint(
        &self,
        claim_name: &str,
        claim_uid: &str,
        sbx: &str,
        next: &mut AbortedClaimCheckpoint,
    ) -> Result<()> {
        let volume_name = format!("home-{sbx}");
        let (member_res, volume_res) = tokio::join!(
            self.members.get_opt(sbx),
            self.volumes.get_opt(&volume_name)
        );
        let member = member_res.map_err(api_error)?;
        let volume = volume_res.map_err(api_error)?;
        if let Some(member) = member {
            if owner_ref_uid(&member, super::API_VERSION, "SandboxClaim", claim_name)
                == Some(claim_uid)
            {
                let member_uid = require_uid(&member, "Sandbox")?;
                merge_uid(&mut next.sandbox_uid, &member_uid, "Sandbox")?;
                if let Some(vol) = volume {
                    if owner_ref_uid_pvc(&vol, SANDBOX_API_VERSION, "Sandbox", sbx)
                        == Some(member_uid.as_str())
                    {
                        let pvc_uid = require_uid_pvc(&vol)?;
                        merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
                    }
                }
            }
        } else if let (Some(vol), Some(expected_sbx_uid)) = (volume, next.sandbox_uid.as_deref()) {
            if owner_ref_uid_pvc(&vol, SANDBOX_API_VERSION, "Sandbox", sbx)
                == Some(expected_sbx_uid)
            {
                let pvc_uid = require_uid_pvc(&vol)?;
                merge_uid(&mut next.pvc_uid, &pvc_uid, "PersistentVolumeClaim")?;
            }
        }
        Ok(())
    }
}

fn require_uid(obj: &DynamicObject, kind: &str) -> Result<String> {
    obj.uid()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| rejected(&format!("Kubernetes {kind} UID missing")))
}

fn require_uid_pvc(pvc: &k8s_openapi::api::core::v1::PersistentVolumeClaim) -> Result<String> {
    pvc.uid()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| rejected("Kubernetes PersistentVolumeClaim UID missing"))
}

fn merge_uid(slot: &mut Option<String>, observed: &str, kind: &str) -> Result<()> {
    match slot.as_deref() {
        Some(existing) if existing != observed => {
            Err(rejected(&format!("aborted {kind} UID mismatch")))
        }
        Some(_) => Ok(()),
        None => {
            *slot = Some(observed.to_owned());
            Ok(())
        }
    }
}

fn owner_ref_uid<'a>(
    obj: &'a DynamicObject,
    api_version: &str,
    kind: &str,
    name: &str,
) -> Option<&'a str> {
    obj.metadata
        .owner_references
        .as_deref()?
        .iter()
        .find(|o| {
            o.api_version == api_version
                && o.kind == kind
                && o.name == name
                && !o.uid.is_empty()
        })
        .map(|o| o.uid.as_str())
}

fn owner_ref_uid_pvc<'a>(
    pvc: &'a k8s_openapi::api::core::v1::PersistentVolumeClaim,
    api_version: &str,
    kind: &str,
    name: &str,
) -> Option<&'a str> {
    pvc.metadata
        .owner_references
        .as_deref()?
        .iter()
        .find(|o| {
            o.api_version == api_version
                && o.kind == kind
                && o.name == name
                && !o.uid.is_empty()
        })
        .map(|o| o.uid.as_str())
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

fn foreground_delete_params_pvc(
    pvc: &k8s_openapi::api::core::v1::PersistentVolumeClaim,
) -> Result<DeleteParams> {
    let uid = require_uid_pvc(pvc)?;
    let resource_version = pvc
        .resource_version()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| rejected("Kubernetes PVC resourceVersion missing for fenced delete"))?;
    Ok(DeleteParams {
        propagation_policy: Some(PropagationPolicy::Foreground),
        preconditions: Some(Preconditions {
            uid: Some(uid),
            resource_version: Some(resource_version),
        }),
        ..DeleteParams::default()
    })
}
